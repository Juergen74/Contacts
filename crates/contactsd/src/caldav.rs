//! A small, read-only CalDAV server for the birthday calendar.
//!
//! It listens on `127.0.0.1` only, so no other computer can reach it, and asks
//! for the password from `config.toml` (HTTP Basic authentication), so other
//! users of the same computer can't read it either. It speaks just enough
//! WebDAV/CalDAV (RFC 4918, RFC 4791) for calendar apps such as Clockenstein
//! (Linux Mint 27, python-caldav) to find one calendar and read its events:
//!
//! - `/` is the principal and the calendar home,
//! - `/birthdays/` is the calendar,
//! - `/birthdays/<uid>.ics` is one yearly event.
//!
//! A `calendar-query` with a time range returns the single days in that range
//! (as if `<C:expand>` was asked for), because Clockenstein stores events as
//! they come and doesn't expand repeating events itself. Every request that
//! would change something is refused with 403.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use base64::Engine as _;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tracing::{debug, warn};

use crate::birthdays::{Day, Event};

/// Path of the calendar collection.
pub const CALENDAR_PATH: &str = "/birthdays/";
/// The calendar's color (Apple's `calendar-color`).
const COLOR: &str = "#E5A50A";
/// Largest request body accepted.
const MAX_BODY: usize = 1 << 20;
/// Largest request head accepted.
const MAX_HEAD: usize = 64 << 10;
/// Idle time after which a connection is closed.
const IDLE: Duration = Duration::from_secs(60);
/// Longest time range expanded, in years.
const MAX_YEARS: i32 = 100;

const DAV: &str = "DAV:";
const CALDAV: &str = "urn:ietf:params:xml:ns:caldav";
const CS: &str = "http://calendarserver.org/ns/";
const ICAL: &str = "http://apple.com/ns/ical/";

/// What the server serves; replaced as a whole when the contacts change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Feed {
    /// The calendar's display name.
    pub name: String,
    /// The password for Basic authentication (any user name is accepted).
    pub password: String,
    /// The events, sorted by UID.
    pub events: Vec<Event>,
}

/// The feed shared between the daemon and the server.
pub type SharedFeed = Arc<RwLock<Feed>>;

/// Listens on `127.0.0.1:port`. Never on any other address.
pub async fn bind(port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).await
}

/// Serves `feed` on `listener` until the task is aborted.
pub async fn run(listener: TcpListener, feed: SharedFeed) {
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                if !peer.ip().is_loopback() {
                    // Can't happen on a loopback socket; refuse anyway.
                    continue;
                }
                let feed = Arc::clone(&feed);
                tokio::spawn(async move {
                    if let Err(e) = connection(stream, feed).await {
                        debug!("birthday calendar connection: {e}");
                    }
                });
            }
            Err(e) => {
                warn!("birthday calendar: accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

/// A parsed request.
#[derive(Debug)]
struct Request {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

/// A response to write.
#[derive(Debug)]
pub struct Response {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

impl Response {
    fn new(status: u16) -> Response {
        Response {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    fn with(mut self, name: &'static str, value: impl Into<String>) -> Response {
        self.headers.push((name, value.into()));
        self
    }

    fn body(mut self, content_type: &str, body: impl Into<Vec<u8>>) -> Response {
        self.headers.push(("Content-Type", content_type.to_owned()));
        self.body = body.into();
        self
    }

    /// The status code.
    pub fn status(&self) -> u16 {
        self.status
    }

    /// The body as text.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// A header's value.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        207 => "Multi-Status",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Payload Too Large",
        _ => "Error",
    }
}

async fn connection(stream: TcpStream, feed: SharedFeed) -> std::io::Result<()> {
    let (read, mut write) = stream.into_split();
    let mut read = BufReader::new(read);
    loop {
        let request = match tokio::time::timeout(IDLE, read_request(&mut read, &mut write)).await {
            Ok(Ok(Some(request))) => request,
            Ok(Ok(None)) | Err(_) => return Ok(()),
            Ok(Err(e)) => {
                let response = Response::new(e.status);
                write_response(&mut write, &response, false, true).await?;
                return Ok(());
            }
        };
        let close = request
            .headers
            .get("connection")
            .is_some_and(|v| v.eq_ignore_ascii_case("close"));
        let head = request.method == "HEAD";
        let response = {
            let feed = feed.read().unwrap_or_else(|e| e.into_inner());
            handle(
                &feed,
                &request.method,
                &request.path,
                &request.headers,
                &request.body,
            )
        };
        debug!(
            "birthday calendar: {} {} -> {}",
            request.method, request.path, response.status
        );
        write_response(&mut write, &response, head, close).await?;
        if close {
            return Ok(());
        }
    }
}

struct HttpError {
    status: u16,
}

impl From<std::io::Error> for HttpError {
    fn from(_: std::io::Error) -> Self {
        HttpError { status: 400 }
    }
}

async fn read_request(
    read: &mut BufReader<tokio::net::tcp::OwnedReadHalf>,
    write: &mut tokio::net::tcp::OwnedWriteHalf,
) -> Result<Option<Request>, HttpError> {
    let mut head = Vec::new();
    loop {
        let mut line = Vec::new();
        let n = (&mut *read)
            .take((MAX_HEAD - head.len()) as u64 + 1)
            .read_until(b'\n', &mut line)
            .await?;
        if n == 0 {
            if head.is_empty() {
                return Ok(None);
            }
            return Err(HttpError { status: 400 });
        }
        if head.len() + line.len() > MAX_HEAD {
            return Err(HttpError { status: 413 });
        }
        if line == b"\r\n" || line == b"\n" {
            if head.is_empty() {
                continue; // Stray empty line between requests.
            }
            break;
        }
        head.extend_from_slice(&line);
    }
    let head = String::from_utf8(head).map_err(|_| HttpError { status: 400 })?;
    let mut lines = head.lines();
    let first = lines.next().unwrap_or_default();
    let mut parts = first.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return Err(HttpError { status: 400 });
    };
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    if headers.contains_key("transfer-encoding") {
        return Err(HttpError { status: 411 });
    }
    let length: usize = match headers.get("content-length") {
        Some(v) => v.parse().map_err(|_| HttpError { status: 400 })?,
        None => 0,
    };
    if length > MAX_BODY {
        return Err(HttpError { status: 413 });
    }
    if length > 0
        && headers
            .get("expect")
            .is_some_and(|v| v.eq_ignore_ascii_case("100-continue"))
    {
        write.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await?;
    }
    let mut body = vec![0; length];
    read.read_exact(&mut body).await?;
    Ok(Some(Request {
        method: method.to_ascii_uppercase(),
        path: target.to_owned(),
        headers,
        body,
    }))
}

async fn write_response(
    write: &mut tokio::net::tcp::OwnedWriteHalf,
    response: &Response,
    head_only: bool,
    close: bool,
) -> std::io::Result<()> {
    let mut out = format!(
        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\n",
        response.status,
        reason(response.status),
        response.body.len()
    );
    for (name, value) in &response.headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    if close {
        out.push_str("Connection: close\r\n");
    }
    out.push_str("\r\n");
    let mut bytes = out.into_bytes();
    if !head_only {
        bytes.extend_from_slice(&response.body);
    }
    write.write_all(&bytes).await?;
    write.flush().await
}

/// A resource of the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Resource {
    /// `/`: principal and calendar home.
    Root,
    /// The calendar.
    Calendar,
    /// One event, by index into [`Feed::events`].
    Item(usize),
}

fn href(feed: &Feed, resource: Resource) -> String {
    match resource {
        Resource::Root => "/".to_owned(),
        Resource::Calendar => CALENDAR_PATH.to_owned(),
        Resource::Item(i) => format!("{CALENDAR_PATH}{}.ics", percent_encode(&feed.events[i].uid)),
    }
}

/// The resource at `path` (a request target or an `href`, maybe a full URL).
fn resource(feed: &Feed, path: &str) -> Option<Resource> {
    let path = match path.find("://") {
        Some(i) => {
            let rest = &path[i + 3..];
            rest.find('/').map_or("/", |j| &rest[j..])
        }
        None => path,
    };
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let path = percent_decode(path)?;
    if path.is_empty() || path == "/" {
        return Some(Resource::Root);
    }
    let rest = path.strip_prefix(CALENDAR_PATH.trim_end_matches('/'))?;
    if rest.is_empty() || rest == "/" {
        return Some(Resource::Calendar);
    }
    let name = rest.strip_prefix('/')?.strip_suffix(".ics")?;
    feed.events
        .binary_search_by(|e| e.uid.as_str().cmp(name))
        .ok()
        .map(Resource::Item)
}

/// Answers one request. Public for tests.
pub fn handle(
    feed: &Feed,
    method: &str,
    path: &str,
    headers: &HashMap<String, String>,
    body: &[u8],
) -> Response {
    let dav = |r: Response| {
        r.with("DAV", "1, 3, calendar-access")
            .with("Allow", "OPTIONS, GET, HEAD, PROPFIND, REPORT")
    };
    if method == "OPTIONS" {
        return dav(Response::new(200));
    }
    if !authorized(feed, headers.get("authorization").map(String::as_str)) {
        return Response::new(401)
            .with(
                "WWW-Authenticate",
                "Basic realm=\"Contacts birthdays\", charset=\"UTF-8\"",
            )
            .body("text/plain; charset=utf-8", "Password required\n");
    }
    let Some(resource) = resource(feed, path) else {
        return Response::new(404).body("text/plain; charset=utf-8", "Not found\n");
    };
    let body = String::from_utf8_lossy(body);
    match method {
        "GET" | "HEAD" => match resource {
            Resource::Item(i) => {
                let ics = feed.events[i].ics();
                Response::new(200)
                    .with("ETag", etag(&ics))
                    .body("text/calendar; charset=utf-8", ics)
            }
            _ => dav(Response::new(200)).body("text/plain; charset=utf-8", "Contacts birthdays\n"),
        },
        "PROPFIND" => {
            let depth = headers.get("depth").map_or("1", String::as_str);
            let xml = Xml::parse(&body);
            let wanted = xml.requested_props();
            let mut resources = vec![resource];
            if depth != "0" {
                match resource {
                    Resource::Root => resources.push(Resource::Calendar),
                    Resource::Calendar => {
                        resources.extend((0..feed.events.len()).map(Resource::Item))
                    }
                    Resource::Item(_) => {}
                }
            }
            multistatus(
                resources
                    .into_iter()
                    .map(|r| propstat_response(feed, r, &wanted, None))
                    .collect(),
            )
        }
        "REPORT" => report(feed, resource, &body),
        "PUT" | "DELETE" | "PROPPATCH" | "MKCOL" | "MKCALENDAR" | "MOVE" | "COPY" | "POST"
        | "LOCK" => Response::new(403).body(
            "text/plain; charset=utf-8",
            "The birthday calendar is read-only. Change birthdays in Contacts.\n",
        ),
        _ => dav(Response::new(405)),
    }
}

fn authorized(feed: &Feed, header: Option<&str>) -> bool {
    if feed.password.is_empty() {
        return false;
    }
    let Some(encoded) = header.and_then(|h| {
        let (scheme, value) = h.trim().split_once(' ')?;
        scheme.eq_ignore_ascii_case("basic").then_some(value.trim())
    }) else {
        return false;
    };
    let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(encoded) else {
        return false;
    };
    let password = match decoded.iter().position(|&b| b == b':') {
        Some(i) => &decoded[i + 1..],
        None => return false,
    };
    constant_time_eq(password, feed.password.as_bytes())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn report(feed: &Feed, resource: Resource, body: &str) -> Response {
    let xml = Xml::parse(body);
    let Some(root) = xml.elements.first() else {
        return Response::new(400);
    };
    let wanted = xml.requested_props();
    match (root.ns.as_str(), root.name.as_str()) {
        (CALDAV, "calendar-multiget") => {
            let mut responses = Vec::new();
            let range = xml.time_range();
            for href in xml.texts(DAV, "href") {
                match self::resource(feed, &href) {
                    Some(r @ Resource::Item(_)) => {
                        responses.push(propstat_response(feed, r, &wanted, range));
                    }
                    _ => responses.push(format!(
                        "<d:response><d:href>{}</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response>",
                        escape_xml(&href)
                    )),
                }
            }
            multistatus(responses)
        }
        (CALDAV, "calendar-query") => {
            if resource == Resource::Root {
                return multistatus(Vec::new());
            }
            let range = xml.time_range();
            let items: Vec<usize> = match resource {
                Resource::Item(i) => vec![i],
                _ => (0..feed.events.len()).collect(),
            };
            let responses = items
                .into_iter()
                .filter(|&i| range.is_none_or(|(from, to)| feed.events[i].instances_ics(from, to).is_some()))
                .map(|i| propstat_response(feed, Resource::Item(i), &wanted, range))
                .collect();
            multistatus(responses)
        }
        _ => Response::new(403).body(
            "application/xml; charset=utf-8",
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<d:error xmlns:d=\"DAV:\"><d:supported-report/></d:error>",
        ),
    }
}

fn multistatus(responses: Vec<String>) -> Response {
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<d:multistatus xmlns:d=\"{DAV}\" xmlns:c=\"{CALDAV}\" xmlns:cs=\"{CS}\" xmlns:ic=\"{ICAL}\">\n"
    );
    for response in responses {
        out.push_str(&response);
        out.push('\n');
    }
    out.push_str("</d:multistatus>\n");
    Response::new(207).body("application/xml; charset=utf-8", out)
}

/// Requested properties: `None` means all (`allprop` or an empty body).
type Wanted = Option<Vec<(String, String)>>;

fn propstat_response(
    feed: &Feed,
    resource: Resource,
    wanted: &Wanted,
    range: Option<(Day, Day)>,
) -> String {
    let all: Vec<(String, String)>;
    let names = match wanted {
        Some(names) => names,
        None => {
            all = all_props(resource);
            &all
        }
    };
    let mut found = String::new();
    let mut missing = String::new();
    for (n, (ns, name)) in names.iter().enumerate() {
        match prop(feed, resource, ns, name, range) {
            Some(value) => found.push_str(&value),
            None => missing.push_str(&format!("<x{n}:{name} xmlns:x{n}=\"{}\"/>", escape_xml(ns))),
        }
    }
    let mut out = format!(
        "<d:response><d:href>{}</d:href>",
        escape_xml(&href(feed, resource))
    );
    if !found.is_empty() {
        out.push_str(&format!(
            "<d:propstat><d:prop>{found}</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>"
        ));
    }
    if !missing.is_empty() {
        out.push_str(&format!(
            "<d:propstat><d:prop>{missing}</d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>"
        ));
    }
    if found.is_empty() && missing.is_empty() {
        out.push_str("<d:propstat><d:prop/><d:status>HTTP/1.1 200 OK</d:status></d:propstat>");
    }
    out.push_str("</d:response>");
    out
}

fn all_props(resource: Resource) -> Vec<(String, String)> {
    let mut names = vec![(DAV, "resourcetype"), (DAV, "displayname")];
    match resource {
        Resource::Root => names.extend([
            (DAV, "current-user-principal"),
            (CALDAV, "calendar-home-set"),
        ]),
        Resource::Calendar => names.extend([
            (CALDAV, "supported-calendar-component-set"),
            (CS, "getctag"),
            (ICAL, "calendar-color"),
        ]),
        Resource::Item(_) => names.extend([(DAV, "getetag"), (DAV, "getcontenttype")]),
    }
    names
        .into_iter()
        .map(|(ns, n)| (ns.to_owned(), n.to_owned()))
        .collect()
}

/// One property of a resource as XML, `None` if it has none.
fn prop(
    feed: &Feed,
    resource: Resource,
    ns: &str,
    name: &str,
    range: Option<(Day, Day)>,
) -> Option<String> {
    let principal = "<d:href>/</d:href>";
    let value = match (ns, name, resource) {
        (DAV, "resourcetype", Resource::Root) => "<d:collection/><d:principal/>".to_owned(),
        (DAV, "resourcetype", Resource::Calendar) => "<d:collection/><c:calendar/>".to_owned(),
        (DAV, "resourcetype", Resource::Item(_)) => String::new(),
        (DAV, "displayname", Resource::Root) => "Contacts".to_owned(),
        (DAV, "displayname", Resource::Calendar) => escape_xml(&feed.name),
        (DAV, "displayname", Resource::Item(i)) => escape_xml(&feed.events[i].summary),
        (DAV, "current-user-principal" | "principal-URL" | "owner", _) => principal.to_owned(),
        (CALDAV, "calendar-home-set", _) => principal.to_owned(),
        (DAV, "current-user-privilege-set", _) => {
            "<d:privilege><d:read/></d:privilege><d:privilege><d:read-current-user-privilege-set/></d:privilege>".to_owned()
        }
        (DAV, "supported-report-set", Resource::Calendar) => {
            "<d:supported-report><d:report><c:calendar-query/></d:report></d:supported-report><d:supported-report><d:report><c:calendar-multiget/></d:report></d:supported-report>".to_owned()
        }
        (CALDAV, "supported-calendar-component-set", Resource::Calendar) => {
            "<c:comp name=\"VEVENT\"/>".to_owned()
        }
        (CS, "getctag", Resource::Calendar) | (DAV, "getetag", Resource::Calendar) => {
            escape_xml(&ctag(feed))
        }
        (ICAL, "calendar-color", Resource::Calendar) => COLOR.to_owned(),
        (DAV, "getetag", Resource::Item(i)) => escape_xml(&etag(&feed.events[i].ics())),
        (DAV, "getcontenttype", Resource::Item(_)) => "text/calendar; charset=utf-8; component=VEVENT".to_owned(),
        (DAV, "getcontenttype", _) => "httpd/unix-directory".to_owned(),
        (CALDAV, "calendar-data", Resource::Item(i)) => {
            let event = &feed.events[i];
            let ics = match range {
                Some((from, to)) => event.instances_ics(from, to).unwrap_or_else(|| event.ics()),
                None => event.ics(),
            };
            escape_xml(&ics)
        }
        _ => return None,
    };
    let prefix = match ns {
        DAV => "d",
        CALDAV => "c",
        CS => "cs",
        _ => "ic",
    };
    Some(if value.is_empty() {
        format!("<{prefix}:{name}/>")
    } else {
        format!("<{prefix}:{name}>{value}</{prefix}:{name}>")
    })
}

/// A stable hash (FNV-1a), so ETags survive a restart of the daemon.
fn fnv(bytes: &[u8], mut hash: u64) -> u64 {
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;

fn etag(ics: &str) -> String {
    format!("\"{:016x}\"", fnv(ics.as_bytes(), FNV_START))
}

fn ctag(feed: &Feed) -> String {
    let hash = feed
        .events
        .iter()
        .fold(fnv(feed.name.as_bytes(), FNV_START), |h, e| {
            fnv(e.ics().as_bytes(), h)
        });
    format!("\"{hash:016x}\"")
}

fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
    out
}

fn unescape_xml(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// One start tag of a request body.
#[derive(Debug)]
struct Element {
    ns: String,
    name: String,
    /// Index of the parent element, `None` for the root.
    parent: Option<usize>,
    attributes: Vec<(String, String)>,
    text: String,
}

/// Just enough XML parsing for PROPFIND and REPORT bodies: elements with their
/// namespace, parent, attributes and text.
#[derive(Debug, Default)]
struct Xml {
    elements: Vec<Element>,
}

impl Xml {
    fn parse(text: &str) -> Xml {
        let mut elements: Vec<Element> = Vec::new();
        // Open elements: (element index, namespace declarations in scope).
        let mut stack: Vec<(usize, HashMap<String, String>)> = Vec::new();
        let mut rest = text;
        while let Some(start) = rest.find('<') {
            let content = &rest[..start];
            if let Some((top, _)) = stack.last() {
                elements[*top].text.push_str(&unescape_xml(content));
            }
            rest = &rest[start..];
            if let Some(after) = rest.strip_prefix("<!--") {
                rest = after.find("-->").map_or("", |end| &after[end + 3..]);
                continue;
            }
            if let Some(after) = rest.strip_prefix("<![CDATA[") {
                let end = after.find("]]>").unwrap_or(after.len());
                if let Some((top, _)) = stack.last() {
                    elements[*top].text.push_str(&after[..end]);
                }
                rest = after.get(end + 3..).unwrap_or("");
                continue;
            }
            let Some(end) = rest.find('>') else { break };
            let tag = &rest[1..end];
            rest = &rest[end + 1..];
            if tag.starts_with('?') || tag.starts_with('!') {
                continue;
            }
            if tag.starts_with('/') {
                stack.pop();
                continue;
            }
            let empty = tag.ends_with('/');
            let tag = tag.trim_end_matches('/');
            let (qname, attrs) = tag
                .split_once(|c: char| c.is_whitespace())
                .unwrap_or((tag, ""));
            let attributes = parse_attributes(attrs);
            let mut scope = stack.last().map(|(_, s)| s.clone()).unwrap_or_default();
            for (key, value) in &attributes {
                if key == "xmlns" {
                    scope.insert(String::new(), value.clone());
                } else if let Some(prefix) = key.strip_prefix("xmlns:") {
                    scope.insert(prefix.to_owned(), value.clone());
                }
            }
            let (prefix, name) = qname.split_once(':').unwrap_or(("", qname));
            let ns = scope.get(prefix).cloned().unwrap_or_default();
            elements.push(Element {
                ns,
                name: name.to_owned(),
                parent: stack.last().map(|(i, _)| *i),
                attributes,
                text: String::new(),
            });
            if !empty {
                stack.push((elements.len() - 1, scope));
            }
        }
        Xml { elements }
    }

    /// The properties asked for in the first `<D:prop>`; `None` for `allprop`
    /// or no body at all.
    fn requested_props(&self) -> Wanted {
        let prop = self
            .elements
            .iter()
            .position(|e| e.ns == DAV && e.name == "prop")?;
        Some(
            self.elements
                .iter()
                .filter(|e| e.parent == Some(prop))
                .map(|e| (e.ns.clone(), e.name.clone()))
                .collect(),
        )
    }

    /// The texts of all elements `ns:name`.
    fn texts(&self, ns: &str, name: &str) -> Vec<String> {
        self.elements
            .iter()
            .filter(|e| e.ns == ns && e.name == name)
            .map(|e| e.text.trim().to_owned())
            .collect()
    }

    /// The days of the first `<C:expand>` or `<C:time-range>`, both included.
    fn time_range(&self) -> Option<(Day, Day)> {
        let element = self
            .elements
            .iter()
            .find(|e| e.ns == CALDAV && e.name == "expand")
            .or_else(|| {
                self.elements
                    .iter()
                    .find(|e| e.ns == CALDAV && e.name == "time-range")
            })?;
        let attribute = |key: &str| {
            element
                .attributes
                .iter()
                .find(|(k, _)| k == key)
                .and_then(|(_, v)| Day::parse(v))
        };
        let from = attribute("start")?;
        let to = attribute("end").unwrap_or(Day {
            year: from.year + 2,
            ..from
        });
        let to = if to.year - from.year > MAX_YEARS {
            Day {
                year: from.year + MAX_YEARS,
                ..to
            }
        } else {
            to
        };
        (from <= to).then_some((from, to))
    }
}

fn parse_attributes(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = text.trim();
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq].trim().to_owned();
        let after = rest[eq + 1..].trim_start();
        let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            break;
        };
        let value_and_rest = &after[1..];
        let Some(end) = value_and_rest.find(quote) else {
            break;
        };
        out.push((key, unescape_xml(&value_and_rest[..end])));
        rest = value_and_rest[end + 1..].trim_start();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::birthdays::Kind;

    fn feed() -> Feed {
        Feed {
            name: "Birthdays".into(),
            password: "pw".into(),
            events: vec![
                Event {
                    uid: "a-birthday".into(),
                    summary: "Anna's Birthday".into(),
                    kind: Kind::Birthday,
                    year: Some(1980),
                    month: 4,
                    day: 1,
                },
                Event {
                    uid: "b-birthday".into(),
                    summary: "Bob & Co's Birthday".into(),
                    kind: Kind::Birthday,
                    year: None,
                    month: 12,
                    day: 24,
                },
            ],
        }
    }

    fn auth(password: &str) -> HashMap<String, String> {
        let token =
            base64::engine::general_purpose::STANDARD.encode(format!("contacts:{password}"));
        HashMap::from([("authorization".to_owned(), format!("Basic {token}"))])
    }

    #[test]
    fn needs_the_password() {
        let feed = feed();
        let r = handle(&feed, "PROPFIND", "/", &HashMap::new(), b"");
        assert_eq!(r.status(), 401);
        assert!(r
            .header("WWW-Authenticate")
            .is_some_and(|v| v.starts_with("Basic")));
        assert_eq!(
            handle(&feed, "PROPFIND", "/", &auth("wrong"), b"").status(),
            401
        );
        assert_eq!(
            handle(&feed, "PROPFIND", "/", &auth("pw"), b"").status(),
            207
        );
        let no_password = Feed {
            password: String::new(),
            ..feed
        };
        assert_eq!(
            handle(&no_password, "PROPFIND", "/", &auth(""), b"").status(),
            401
        );
    }

    #[test]
    fn discovery() {
        let feed = feed();
        let body = br#"<?xml version="1.0"?><propfind xmlns="DAV:"><prop><current-user-principal/><foo xmlns="urn:x"/></prop></propfind>"#;
        let mut headers = auth("pw");
        headers.insert("depth".into(), "0".into());
        let r = handle(&feed, "PROPFIND", "/", &headers, body);
        let text = r.text();
        assert!(
            text.contains(
                "<d:current-user-principal><d:href>/</d:href></d:current-user-principal>"
            ),
            "{text}"
        );
        assert!(text.contains("<x1:foo xmlns:x1=\"urn:x\"/>"), "{text}");
        assert!(text.contains("404 Not Found"), "{text}");

        let body = br#"<D:propfind xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav"><D:prop><D:resourcetype/><D:displayname/><C:supported-calendar-component-set/></D:prop></D:propfind>"#;
        headers.insert("depth".into(), "1".into());
        let text = handle(&feed, "PROPFIND", "/", &headers, body).text();
        assert!(text.contains("<d:href>/birthdays/</d:href>"), "{text}");
        assert!(
            text.contains("<d:resourcetype><d:collection/><c:calendar/></d:resourcetype>"),
            "{text}"
        );
        assert!(
            text.contains("<d:displayname>Birthdays</d:displayname>"),
            "{text}"
        );
    }

    #[test]
    fn query_expands_the_range() {
        let feed = feed();
        let body = br#"<C:calendar-query xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav">
<D:prop><D:getetag/><C:calendar-data><C:expand start="20261220T230000Z" end="20270131T230000Z"/></C:calendar-data></D:prop>
<C:filter><C:comp-filter name="VCALENDAR"><C:comp-filter name="VEVENT"><C:time-range start="20261220T230000Z" end="20270131T230000Z"/></C:comp-filter></C:comp-filter></C:filter></C:calendar-query>"#;
        let r = handle(&feed, "REPORT", "/birthdays/", &auth("pw"), body);
        assert_eq!(r.status(), 207);
        let text = r.text();
        assert!(
            !text.contains("a-birthday.ics"),
            "April is out of range: {text}"
        );
        assert!(
            text.contains("<d:href>/birthdays/b-birthday.ics</d:href>"),
            "{text}"
        );
        assert!(text.contains("DTSTART;VALUE=DATE:20261224"), "{text}");
        assert!(text.contains("RECURRENCE-ID"), "{text}");
        assert!(!text.contains("RRULE"), "{text}");
        assert!(text.contains("Bob &amp; Co"), "{text}");
    }

    #[test]
    fn multiget_and_get() {
        let feed = feed();
        let body = br#"<c:calendar-multiget xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:prop><d:getetag/><c:calendar-data/></d:prop><d:href>/birthdays/a-birthday.ics</d:href><d:href>http://127.0.0.1:52640/birthdays/missing.ics</d:href></c:calendar-multiget>"#;
        let text = handle(&feed, "REPORT", "/birthdays/", &auth("pw"), body).text();
        assert!(text.contains("RRULE:FREQ=YEARLY"), "{text}");
        assert!(
            text.contains("missing.ics</d:href><d:status>HTTP/1.1 404"),
            "{text}"
        );
        let r = handle(&feed, "GET", "/birthdays/a-birthday.ics", &auth("pw"), b"");
        assert_eq!(r.status(), 200);
        assert!(r.text().starts_with("BEGIN:VCALENDAR\r\n"));
        assert!(r.header("ETag").is_some());
        assert_eq!(
            handle(&feed, "GET", "/birthdays/x.ics", &auth("pw"), b"").status(),
            404
        );
    }

    #[test]
    fn read_only() {
        let feed = feed();
        for method in ["PUT", "DELETE", "PROPPATCH", "MKCALENDAR"] {
            assert_eq!(
                handle(
                    &feed,
                    method,
                    "/birthdays/a-birthday.ics",
                    &auth("pw"),
                    b"x"
                )
                .status(),
                403,
                "{method}"
            );
        }
    }
}
