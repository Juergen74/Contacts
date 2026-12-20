//! The contact model and its mapping to and from vCards.

use vcard_lite::{
    decode_binary, encode_base64, escape_text, split_list, split_structured, Param, Property,
    VCard, Version,
};

use crate::config::{Config, DisplayOrder};
use crate::phone::strip_tel_prefix;

/// Whether a card describes a person or a company.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A person (the default).
    #[default]
    Person,
    /// A company card (`X-ABShowAs:COMPANY` in Apple exports, `KIND:org` in vCard 4.0).
    Organization,
}

/// The structured name (`N`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Name {
    /// Honorific prefix, e.g. "Dr.".
    pub prefix: String,
    /// Given (first) name.
    pub given: String,
    /// Middle name(s).
    pub middle: String,
    /// Family (last) name.
    pub family: String,
    /// Honorific suffix, e.g. "jun.".
    pub suffix: String,
}

impl Name {
    /// Whether every part is empty.
    pub fn is_empty(&self) -> bool {
        [
            &self.prefix,
            &self.given,
            &self.middle,
            &self.family,
            &self.suffix,
        ]
        .iter()
        .all(|s| s.trim().is_empty())
    }
}

/// A postal address (`ADR`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Address {
    /// Post office box.
    pub po_box: String,
    /// Extended address (apartment, suite).
    pub extended: String,
    /// Street and house number; may contain newlines.
    pub street: String,
    /// City.
    pub locality: String,
    /// State or region.
    pub region: String,
    /// Postal code.
    pub postal_code: String,
    /// Country name.
    pub country: String,
}

impl Address {
    /// Whether every part is empty.
    pub fn is_empty(&self) -> bool {
        self.parts().iter().all(|s| s.trim().is_empty())
    }

    fn parts(&self) -> [&String; 7] {
        [
            &self.po_box,
            &self.extended,
            &self.street,
            &self.locality,
            &self.region,
            &self.postal_code,
            &self.country,
        ]
    }
}

/// A date whose year may be unknown, such as a birthday without year.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PartialDate {
    /// The year, `None` when omitted (Apple's 1604 placeholder, vCard 4.0 `--MMDD`).
    pub year: Option<i32>,
    /// Month, 1–12.
    pub month: u8,
    /// Day of month, 1–31.
    pub day: u8,
}

/// Apple's placeholder year for dates without a year.
const APPLE_NO_YEAR: i32 = 1604;

impl PartialDate {
    /// Parses `YYYY-MM-DD`, `YYYYMMDD`, `--MMDD` and `--MM-DD`, ignoring a time part
    /// after `T`. The year 1604 (Apple's "no year") becomes `None`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let date = text.split(['T', 't']).next().unwrap_or_default();
        let (year, rest) = if let Some(rest) = date.strip_prefix("--") {
            (None, rest.to_owned())
        } else {
            let compact: String = date.chars().filter(|c| *c != '-').collect();
            if compact.len() != 8 {
                return None;
            }
            let year: i32 = compact.get(..4)?.parse().ok()?;
            (Some(year), compact[4..].to_owned())
        };
        let rest: String = rest.chars().filter(|c| *c != '-').collect();
        if rest.len() != 4 || !rest.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let month: u8 = rest[..2].parse().ok()?;
        let day: u8 = rest[2..].parse().ok()?;
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        Some(Self {
            year: year.filter(|y| *y != APPLE_NO_YEAR),
            month,
            day,
        })
    }

    /// The value and parameters to write for this date in the given version.
    fn to_value(self, version: Version) -> (String, Vec<Param>) {
        match (self.year, version) {
            (Some(y), Version::V3) => (format!("{y:04}-{:02}-{:02}", self.month, self.day), vec![]),
            (Some(y), Version::V4) => (format!("{y:04}{:02}{:02}", self.month, self.day), vec![]),
            (None, Version::V3) => (
                format!("{APPLE_NO_YEAR}-{:02}-{:02}", self.month, self.day),
                vec![Param::new(
                    "X-APPLE-OMIT-YEAR",
                    &[APPLE_NO_YEAR.to_string().as_str()],
                )],
            ),
            (None, Version::V4) => (format!("--{:02}{:02}", self.month, self.day), vec![]),
        }
    }
}

/// An embedded photo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Photo {
    /// The encoded image bytes.
    pub bytes: Vec<u8>,
    /// The media type, e.g. `image/jpeg`.
    pub mime: String,
}

/// The label of a phone number, email, URL, address or date.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub enum Label {
    /// Mobile phone.
    Mobile,
    /// iPhone (Apple's own label).
    Iphone,
    /// Home.
    Home,
    /// Work.
    Work,
    /// Main number.
    Main,
    /// Home fax.
    HomeFax,
    /// Work fax.
    WorkFax,
    /// Pager.
    Pager,
    /// Other, or no label at all.
    #[default]
    Other,
    /// Any other label: a user-defined text such as "Ferienhaus", or an Apple
    /// built-in label without its own variant, kept in Apple's form
    /// (`_$!<HomePage>!$_`, `_$!<Anniversary>!$_`).
    Custom(String),
}

/// Which kind of field a label belongs to; decides how `TYPE` values map to labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldKind {
    Phone,
    Email,
    Url,
    Address,
    Date,
}

/// Apple's built-in labels that have their own [`Label`] variant.
const APPLE_LABELS: [(&str, Label); 9] = [
    ("Mobile", Label::Mobile),
    ("iPhone", Label::Iphone),
    ("Home", Label::Home),
    ("Work", Label::Work),
    ("Main", Label::Main),
    ("HomeFAX", Label::HomeFax),
    ("WorkFAX", Label::WorkFax),
    ("Pager", Label::Pager),
    ("Other", Label::Other),
];

/// `_$!<Name>!$_` → `Name`.
fn apple_inner(text: &str) -> Option<&str> {
    text.strip_prefix("_$!<")?.strip_suffix(">!$_")
}

impl Label {
    /// The label for an Apple `X-ABLabel` value: built-in labels such as
    /// `_$!<Mobile>!$_` map to their variant (case-insensitive), everything else is
    /// [`Label::Custom`] with the text unchanged.
    pub fn from_apple(text: &str) -> Label {
        if let Some(inner) = apple_inner(text) {
            if let Some((_, label)) = APPLE_LABELS
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(inner))
            {
                return label.clone();
            }
        }
        Label::Custom(text.to_owned())
    }

    /// The `X-ABLabel` text Apple uses for this label.
    pub fn apple_text(&self) -> String {
        match self {
            Label::Custom(text) => text.clone(),
            other => {
                let name = APPLE_LABELS
                    .iter()
                    .find(|(_, label)| label == other)
                    .map_or("Other", |(name, _)| *name);
                format!("_$!<{name}>!$_")
            }
        }
    }

    /// A short English label for display: "mobile", "home fax", or the custom text
    /// (Apple built-ins such as `_$!<HomePage>!$_` shown as "homepage").
    pub fn display(&self) -> String {
        match self {
            Label::Mobile => "mobile".into(),
            Label::Iphone => "iPhone".into(),
            Label::Home => "home".into(),
            Label::Work => "work".into(),
            Label::Main => "main".into(),
            Label::HomeFax => "home fax".into(),
            Label::WorkFax => "work fax".into(),
            Label::Pager => "pager".into(),
            Label::Other => "other".into(),
            Label::Custom(text) => match apple_inner(text) {
                Some(inner) => inner.to_lowercase(),
                None => text.clone(),
            },
        }
    }

    /// The label as the D-Bus API names it: `mobile`, `iphone`, `home`, `work`,
    /// `main`, `home_fax`, `work_fax`, `pager`, `other`, or the custom text.
    pub fn api_name(&self) -> String {
        match self {
            Label::Iphone => "iphone".into(),
            Label::HomeFax => "home_fax".into(),
            Label::WorkFax => "work_fax".into(),
            Label::Custom(_) => self.display(),
            _ => self.display(),
        }
    }

    /// The `TYPE` values that express this label, or `None` when it needs an
    /// `X-ABLabel`.
    fn canonical_types(&self, kind: FieldKind) -> Option<&'static [&'static str]> {
        match (self, kind) {
            (Label::Other, _) => Some(&[]),
            (Label::Home, _) => Some(&["HOME"]),
            (Label::Work, _) => Some(&["WORK"]),
            (Label::Mobile, FieldKind::Phone) => Some(&["CELL"]),
            (Label::Iphone, FieldKind::Phone) => Some(&["IPHONE"]),
            (Label::Main, FieldKind::Phone) => Some(&["MAIN"]),
            (Label::HomeFax, FieldKind::Phone) => Some(&["HOME", "FAX"]),
            (Label::WorkFax, FieldKind::Phone) => Some(&["WORK", "FAX"]),
            (Label::Pager, FieldKind::Phone) => Some(&["PAGER"]),
            _ => None,
        }
    }

    /// The label expressed by a list of `TYPE` values.
    fn from_types(types: &[String], kind: FieldKind) -> Label {
        let has = |t: &str| types.iter().any(|v| v.eq_ignore_ascii_case(t));
        match kind {
            FieldKind::Phone if has("IPHONE") => Label::Iphone,
            FieldKind::Phone if has("FAX") && has("HOME") => Label::HomeFax,
            FieldKind::Phone if has("FAX") && has("WORK") => Label::WorkFax,
            FieldKind::Phone if has("PAGER") => Label::Pager,
            FieldKind::Phone if has("CELL") => Label::Mobile,
            FieldKind::Phone if has("MAIN") => Label::Main,
            FieldKind::Date => Label::Other,
            _ if has("HOME") => Label::Home,
            _ if has("WORK") => Label::Work,
            _ => Label::Other,
        }
    }
}

/// `TYPE` values that only say what a label says; dropped when the label changes.
const LABEL_TYPES: [&str; 8] = [
    "CELL", "IPHONE", "HOME", "WORK", "MAIN", "FAX", "PAGER", "OTHER",
];

/// A value with a label, such as a phone number.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Labeled<T> {
    /// The label.
    pub label: Label,
    /// The value.
    pub value: T,
    /// Marked as preferred (`TYPE=pref` / `PREF=1`).
    pub preferred: bool,
    /// Parameters not expressed by `label` and `preferred` (such as `TYPE=VOICE`,
    /// `TYPE=INTERNET` or `LABEL=…`), written back unchanged.
    pub params: Vec<Param>,
    /// The other properties of the same Apple `itemN` group (such as `X-ABLabel` or
    /// `X-ABADR`), without their group name. Written back in a fresh group.
    pub related: Vec<Property>,
}

impl<T> Labeled<T> {
    /// A labeled value without extra parameters.
    pub fn new(label: Label, value: T) -> Self {
        Self {
            label,
            value,
            preferred: false,
            params: Vec::new(),
            related: Vec::new(),
        }
    }

    /// Changes the label and drops the parameters and `X-ABLabel` that expressed the
    /// old one. Use this when the user picks a new label.
    pub fn set_label(&mut self, label: Label) {
        if label == self.label {
            return;
        }
        self.label = label;
        self.related.retain(|p| p.name != "X-ABLABEL");
        for param in &mut self.params {
            if param.name == "TYPE" {
                param
                    .values
                    .retain(|v| !LABEL_TYPES.iter().any(|t| t.eq_ignore_ascii_case(v)));
            }
        }
        self.params
            .retain(|p| !(p.name == "TYPE" && p.values.is_empty()));
    }
}

/// One contact.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Contact {
    /// The unique id (`UID`); also names the store file.
    pub uid: String,
    /// Person or company card.
    pub kind: Kind,
    /// The formatted name (`FN`) as read, unescaped. Empty if the card has none.
    pub formatted_name: String,
    /// The structured name (`N`).
    pub name: Name,
    /// Nickname.
    pub nickname: String,
    /// Company.
    pub organization: String,
    /// Department.
    pub department: String,
    /// Job title.
    pub job_title: String,
    /// Phone numbers, as written (no normalization).
    pub phones: Vec<Labeled<String>>,
    /// Email addresses.
    pub emails: Vec<Labeled<String>>,
    /// Web pages.
    pub urls: Vec<Labeled<String>>,
    /// Postal addresses.
    pub addresses: Vec<Labeled<Address>>,
    /// Birthday.
    pub birthday: Option<PartialDate>,
    /// Other dates (Apple `X-ABDATE`, e.g. anniversaries).
    pub dates: Vec<Labeled<PartialDate>>,
    /// Free-text note.
    pub note: String,
    /// Photo.
    pub photo: Option<Photo>,
    /// Categories (groups).
    pub categories: Vec<String>,
    /// Every property not modelled above, kept for a lossless save.
    pub extra: Vec<Property>,
}

/// Parameters that never change a property's meaning for the modelled fields.
fn trivial_params(property: &Property, allowed: &[&str]) -> bool {
    property.params.iter().all(|p| {
        allowed.iter().any(|a| p.name.eq_ignore_ascii_case(a))
            || (p.name == "VALUE"
                && p.values.iter().all(|v| {
                    ["text", "date", "uri", "date-and-or-time"]
                        .iter()
                        .any(|ok| ok.eq_ignore_ascii_case(v))
                }))
    })
}

/// Media type from the first bytes of an image.
pub(crate) fn sniff_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0xFF, 0xD8]) {
        "image/jpeg"
    } else if bytes.starts_with(b"\x89PNG") {
        "image/png"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else {
        "application/octet-stream"
    }
}

/// Is this property one of the labeled fields (and readable as one)?
fn labeled_kind(property: &Property) -> Option<FieldKind> {
    match property.name.as_str() {
        "TEL" => Some(FieldKind::Phone),
        "EMAIL" => Some(FieldKind::Email),
        "URL" => Some(FieldKind::Url),
        "ADR" => Some(FieldKind::Address),
        "X-ABDATE" if PartialDate::parse(&property.value).is_some() => Some(FieldKind::Date),
        _ => None,
    }
}

/// Reads label, preference and remaining parameters of a labeled property.
fn read_labeled<T>(
    property: &Property,
    related: Vec<Property>,
    kind: FieldKind,
    value: T,
) -> Labeled<T> {
    let mut types: Vec<String> = Vec::new();
    let mut params = Vec::new();
    let mut preferred = false;
    for param in &property.params {
        if param.name == "TYPE" {
            types.extend(
                param
                    .values
                    .iter()
                    .flat_map(|v| v.split(','))
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned),
            );
        } else if param.name == "PREF" {
            preferred = true;
        } else if param.values.is_empty() {
            types.push(param.name.clone());
        } else if param.name == "VALUE" && kind == FieldKind::Phone {
            // TEL;VALUE=uri:tel:… is stored as a plain number.
        } else {
            params.push(param.clone());
        }
    }
    if types.iter().any(|t| t.eq_ignore_ascii_case("pref")) {
        preferred = true;
        types.retain(|t| !t.eq_ignore_ascii_case("pref"));
    }

    let label = match related.iter().find(|p| p.name == "X-ABLABEL") {
        Some(apple) => Label::from_apple(&apple.text()),
        None => {
            let label = Label::from_types(&types, kind);
            for consumed in label.canonical_types(kind).unwrap_or_default() {
                if let Some(i) = types.iter().position(|t| t.eq_ignore_ascii_case(consumed)) {
                    types.remove(i);
                }
            }
            label
        }
    };
    if !types.is_empty() {
        let values: Vec<&str> = types.iter().map(String::as_str).collect();
        params.insert(0, Param::new("TYPE", &values));
    }
    Labeled {
        label,
        value,
        preferred,
        params,
        related,
    }
}

/// Numbers Apple item groups while a card is written.
struct Groups {
    next: usize,
}

impl Groups {
    fn take(&mut self) -> String {
        self.next += 1;
        format!("item{}", self.next)
    }
}

/// Writes a labeled property (and its related properties) to `out`.
fn write_labeled<T>(
    out: &mut VCard,
    groups: &mut Groups,
    name: &str,
    value: String,
    field: &Labeled<T>,
    kind: FieldKind,
    version: Version,
) {
    let mut related = field.related.clone();
    // An X-ABLabel that no longer says what the label says is replaced.
    if let Some(i) = related.iter().position(|p| p.name == "X-ABLABEL") {
        if Label::from_apple(&related[i].text()) != field.label {
            related.remove(i);
        }
    }
    let has_apple_label = related.iter().any(|p| p.name == "X-ABLABEL");

    let mut params = Vec::new();
    if !has_apple_label {
        match field.label.canonical_types(kind) {
            Some(types) => {
                for t in types {
                    let t = match version {
                        Version::V3 => t.to_string(),
                        Version::V4 => t.to_ascii_lowercase(),
                    };
                    params.push(Param::new("TYPE", &[t.as_str()]));
                }
            }
            None => related.insert(
                0,
                Property::new("X-ABLabel", escape_text(&field.label.apple_text())),
            ),
        }
    }
    for param in &field.params {
        if param.name == "TYPE" {
            for v in &param.values {
                params.push(Param::new("TYPE", &[v.as_str()]));
            }
        } else {
            params.push(param.clone());
        }
    }
    if field.preferred {
        match version {
            Version::V3 => params.push(Param::new("TYPE", &["pref"])),
            Version::V4 => params.push(Param::new("PREF", &["1"])),
        }
    }

    let group = (!related.is_empty()).then(|| groups.take());
    out.push(Property {
        group: group.clone(),
        name: name.to_owned(),
        params,
        value,
    });
    for mut property in related {
        property.group = group.clone();
        out.push(property);
    }
}

fn component(parts: &[String], i: usize) -> String {
    parts.get(i).cloned().unwrap_or_default()
}

fn join_structured(parts: &[&str]) -> String {
    parts
        .iter()
        .map(|p| escape_text(p))
        .collect::<Vec<_>>()
        .join(";")
}

/// `FN`/`N` text cleaned the way FritzMonitor's `unescapeName` does: newlines become
/// spaces, spaces and tabs are trimmed.
fn clean_name(text: &str) -> String {
    text.replace('\n', " ").trim_matches([' ', '\t']).to_owned()
}

fn is_item_group(group: &str) -> bool {
    group.len() > 4
        && group[..4].eq_ignore_ascii_case("item")
        && group[4..].bytes().all(|b| b.is_ascii_digit())
}

impl Contact {
    /// Reads a contact from a parsed vCard. Never fails: whatever is not understood
    /// goes to [`Contact::extra`]. A card without `UID` gets an empty `uid`; the store
    /// assigns one.
    pub fn from_vcard(card: &VCard) -> Contact {
        let props = &card.properties;

        // Each group belongs to the first labeled property in it.
        let mut owner: Vec<(String, usize)> = Vec::new();
        for (i, p) in props.iter().enumerate() {
            if let (Some(group), Some(_)) = (&p.group, labeled_kind(p)) {
                if !owner.iter().any(|(g, _)| g.eq_ignore_ascii_case(group)) {
                    owner.push((group.clone(), i));
                }
            }
        }
        let owner_of = |p: &Property| {
            p.group.as_ref().and_then(|g| {
                owner
                    .iter()
                    .find(|(o, _)| o.eq_ignore_ascii_case(g))
                    .map(|(_, i)| *i)
            })
        };

        let mut c = Contact::default();
        let mut seen_n = false;
        let mut seen = std::collections::HashSet::new();
        for (i, p) in props.iter().enumerate() {
            let group_owner = owner_of(p);
            if group_owner.is_some_and(|o| o != i) {
                continue; // read as `related` of its owner
            }
            if let Some(kind) = labeled_kind(p) {
                let related: Vec<Property> = if group_owner == Some(i) {
                    props
                        .iter()
                        .enumerate()
                        .filter(|(j, q)| *j != i && owner_of(q) == Some(i))
                        .map(|(_, q)| Property {
                            group: None,
                            ..q.clone()
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                match kind {
                    FieldKind::Phone => {
                        let number = strip_tel_prefix(p.value.trim()).to_owned();
                        c.phones.push(read_labeled(p, related, kind, number));
                    }
                    FieldKind::Email => {
                        c.emails
                            .push(read_labeled(p, related, kind, p.value.trim().to_owned()))
                    }
                    FieldKind::Url => {
                        c.urls
                            .push(read_labeled(p, related, kind, p.value.trim().to_owned()))
                    }
                    FieldKind::Address => {
                        let parts = split_structured(&p.value);
                        let address = Address {
                            po_box: component(&parts, 0),
                            extended: component(&parts, 1),
                            street: component(&parts, 2),
                            locality: component(&parts, 3),
                            region: component(&parts, 4),
                            postal_code: component(&parts, 5),
                            country: component(&parts, 6),
                        };
                        c.addresses.push(read_labeled(p, related, kind, address));
                    }
                    FieldKind::Date => {
                        if let Some(date) = PartialDate::parse(&p.value) {
                            let mut field = read_labeled(p, related, kind, date);
                            field.params.retain(|q| q.name != "X-APPLE-OMIT-YEAR");
                            c.dates.push(field);
                        }
                    }
                }
                continue;
            }

            let first = |name: &str, seen: &mut std::collections::HashSet<String>| {
                seen.insert(name.to_owned())
            };
            let handled = match p.name.as_str() {
                "VERSION" => true,
                "FN" if c.formatted_name.is_empty() && !clean_name(&p.text()).is_empty() => {
                    c.formatted_name = p.text();
                    true
                }
                "N" if !seen_n => {
                    seen_n = true;
                    let parts = split_structured(&p.value);
                    c.name = Name {
                        family: component(&parts, 0),
                        given: component(&parts, 1),
                        middle: component(&parts, 2),
                        prefix: component(&parts, 3),
                        suffix: component(&parts, 4),
                    };
                    true
                }
                "UID" if trivial_params(p, &[]) && first("UID", &mut seen) => {
                    c.uid = p.value.trim().to_owned();
                    true
                }
                "NICKNAME" if trivial_params(p, &[]) && first("NICKNAME", &mut seen) => {
                    c.nickname = p.text();
                    true
                }
                "ORG" if trivial_params(p, &[]) && first("ORG", &mut seen) => {
                    let parts = split_structured(&p.value);
                    c.organization = component(&parts, 0);
                    c.department = parts
                        .iter()
                        .skip(1)
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ");
                    true
                }
                "TITLE" if trivial_params(p, &[]) && first("TITLE", &mut seen) => {
                    c.job_title = p.text();
                    true
                }
                "NOTE" if trivial_params(p, &[]) && first("NOTE", &mut seen) => {
                    c.note = p.text();
                    true
                }
                "CATEGORIES" if trivial_params(p, &[]) && first("CATEGORIES", &mut seen) => {
                    c.categories = split_list(&p.value)
                        .into_iter()
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .collect();
                    true
                }
                "BDAY" if c.birthday.is_none() && trivial_params(p, &["X-APPLE-OMIT-YEAR"]) => {
                    c.birthday = PartialDate::parse(&p.value);
                    c.birthday.is_some()
                }
                "PHOTO"
                    if c.photo.is_none()
                        && trivial_params(p, &["ENCODING", "TYPE", "MEDIATYPE", "BASE64"]) =>
                {
                    match decode_binary(p) {
                        Some((bytes, mime)) if !bytes.is_empty() => {
                            let mime = mime.unwrap_or_else(|| sniff_mime(&bytes).to_owned());
                            c.photo = Some(Photo { bytes, mime });
                            true
                        }
                        _ => false,
                    }
                }
                "KIND" if p.value.trim().eq_ignore_ascii_case("org") && trivial_params(p, &[]) => {
                    c.kind = Kind::Organization;
                    true
                }
                "X-ABSHOWAS" if p.value.trim().eq_ignore_ascii_case("COMPANY") => {
                    c.kind = Kind::Organization;
                    true
                }
                _ => false,
            };
            if !handled {
                c.extra.push(p.clone());
            }
        }
        c
    }

    /// Writes the contact as a vCard for the store (vCard 4.0 conventions).
    pub fn to_vcard(&self) -> VCard {
        self.to_vcard_for(Version::V4)
    }

    /// Writes the contact as a vCard using the conventions of `version`:
    /// `PREF=1` / `KIND:org` / `--MMDD` in 4.0, `TYPE=pref` / `X-ABShowAs:COMPANY` /
    /// Apple's 1604 year in 3.0. Pass the result to `vcard_lite::write` with the
    /// same version.
    pub fn to_vcard_for(&self, version: Version) -> VCard {
        let mut card = VCard::new();
        let mut groups = Groups { next: 0 };
        let v3 = version == Version::V3;

        if self.kind == Kind::Organization && !v3 {
            card.push(Property::new("KIND", "org"));
        }
        if v3 || !self.name.is_empty() {
            let n = &self.name;
            card.push(Property::new(
                "N",
                join_structured(&[&n.family, &n.given, &n.middle, &n.prefix, &n.suffix]),
            ));
        }
        if !self.formatted_name.is_empty() {
            card.push(Property::new("FN", escape_text(&self.formatted_name)));
        }
        if !self.nickname.is_empty() {
            card.push(Property::new("NICKNAME", escape_text(&self.nickname)));
        }
        if !self.organization.is_empty() || !self.department.is_empty() {
            let value = if v3 || !self.department.is_empty() {
                join_structured(&[&self.organization, &self.department])
            } else {
                escape_text(&self.organization)
            };
            card.push(Property::new("ORG", value));
        }
        if !self.job_title.is_empty() {
            card.push(Property::new("TITLE", escape_text(&self.job_title)));
        }
        for f in &self.phones {
            let value = f.value.clone();
            write_labeled(
                &mut card,
                &mut groups,
                "TEL",
                value,
                f,
                FieldKind::Phone,
                version,
            );
        }
        for f in &self.emails {
            let value = f.value.clone();
            write_labeled(
                &mut card,
                &mut groups,
                "EMAIL",
                value,
                f,
                FieldKind::Email,
                version,
            );
        }
        for f in &self.addresses {
            let a = &f.value;
            let value = join_structured(&a.parts().map(String::as_str));
            write_labeled(
                &mut card,
                &mut groups,
                "ADR",
                value,
                f,
                FieldKind::Address,
                version,
            );
        }
        for f in &self.urls {
            let value = f.value.clone();
            write_labeled(
                &mut card,
                &mut groups,
                "URL",
                value,
                f,
                FieldKind::Url,
                version,
            );
        }
        if let Some(birthday) = self.birthday {
            let (value, params) = birthday.to_value(version);
            card.push(Property {
                params,
                ..Property::new("BDAY", value)
            });
        }
        for f in &self.dates {
            let (value, extra) = f.value.to_value(version);
            let mut field = f.clone();
            field.params.extend(extra);
            write_labeled(
                &mut card,
                &mut groups,
                "X-ABDATE",
                value,
                &field,
                FieldKind::Date,
                version,
            );
        }
        if !self.note.is_empty() {
            card.push(Property::new("NOTE", escape_text(&self.note)));
        }
        if let Some(photo) = &self.photo {
            let data = encode_base64(&photo.bytes);
            let property = match version {
                Version::V4 => Property::new("PHOTO", format!("data:{};base64,{data}", photo.mime)),
                Version::V3 => {
                    let kind = photo
                        .mime
                        .strip_prefix("image/")
                        .unwrap_or(&photo.mime)
                        .to_ascii_uppercase();
                    Property::new("PHOTO", data)
                        .with_param("ENCODING", &["b"])
                        .with_param("TYPE", &[kind.as_str()])
                }
            };
            card.push(property);
        }
        if !self.categories.is_empty() {
            let value = self
                .categories
                .iter()
                .map(|c| escape_text(c))
                .collect::<Vec<_>>()
                .join(",");
            card.push(Property::new("CATEGORIES", value));
        }
        if self.kind == Kind::Organization && v3 {
            card.push(Property::new("X-ABShowAs", "COMPANY"));
        }
        if !self.uid.is_empty() {
            card.push(Property::new("UID", self.uid.clone()));
        }

        // Extra properties keep their groups; Apple item groups are renumbered so
        // they never collide with the ones written above.
        let mut renamed: Vec<(String, String)> = Vec::new();
        for p in &self.extra {
            let mut p = p.clone();
            if let Some(group) = p.group.as_ref().filter(|g| is_item_group(g)) {
                let new = match renamed
                    .iter()
                    .find(|(old, _)| old.eq_ignore_ascii_case(group))
                {
                    Some((_, new)) => new.clone(),
                    None => {
                        let new = groups.take();
                        renamed.push((group.clone(), new.clone()));
                        new
                    }
                };
                p.group = Some(new);
            }
            card.push(p);
        }
        card
    }

    /// The name parts joined in the given order, empty parts skipped.
    pub fn composed_name(&self, order: DisplayOrder) -> String {
        let n = &self.name;
        let parts: [&str; 5] = match order {
            DisplayOrder::GivenFirst => [&n.prefix, &n.given, &n.middle, &n.family, &n.suffix],
            DisplayOrder::FamilyFirst => [&n.prefix, &n.family, &n.given, &n.middle, &n.suffix],
        };
        parts
            .iter()
            .map(|p| clean_name(p))
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The name to show in lists and on the card: `FN`, else the name parts in
    /// `display_order`, else the company, else the first email, else the first phone
    /// number, else `"No Name"`.
    pub fn display_name(&self, config: &Config) -> String {
        let formatted = clean_name(&self.formatted_name);
        if !formatted.is_empty() {
            return formatted;
        }
        let composed = self.composed_name(config.display_order);
        if !composed.is_empty() {
            return composed;
        }
        [
            Some(&self.organization),
            self.emails.first().map(|e| &e.value),
            self.phones.first().map(|p| &p.value),
        ]
        .into_iter()
        .flatten()
        .map(|s| clean_name(s))
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| "No Name".to_owned())
    }

    /// The name FritzMonitor would show for a call from this contact: `FN`, else
    /// `"Given Family"` from `N`, else the company. Empty means the contact is not
    /// listed in number lookups.
    pub fn lookup_name(&self) -> String {
        let formatted = clean_name(&self.formatted_name);
        if !formatted.is_empty() {
            return formatted;
        }
        let structured = [&self.name.given, &self.name.family]
            .iter()
            .map(|p| clean_name(p))
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if !structured.is_empty() {
            return structured;
        }
        clean_name(&self.organization)
    }

    /// Sets [`Contact::formatted_name`] from the name parts (or the company for a
    /// company card), as an editor should after the name was changed.
    pub fn update_formatted_name(&mut self, order: DisplayOrder) {
        let composed = self.composed_name(order);
        self.formatted_name = if self.kind == Kind::Organization || composed.is_empty() {
            self.organization.trim().to_owned()
        } else {
            composed
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        let d = |y, m, day| {
            Some(PartialDate {
                year: y,
                month: m,
                day,
            })
        };
        assert_eq!(PartialDate::parse("1980-04-01"), d(Some(1980), 4, 1));
        assert_eq!(PartialDate::parse("19800401"), d(Some(1980), 4, 1));
        assert_eq!(
            PartialDate::parse("1980-04-01T00:00:00Z"),
            d(Some(1980), 4, 1)
        );
        assert_eq!(PartialDate::parse("1604-03-15"), d(None, 3, 15));
        assert_eq!(PartialDate::parse("--0315"), d(None, 3, 15));
        assert_eq!(PartialDate::parse("--03-15"), d(None, 3, 15));
        for bad in [
            "",
            "1980",
            "1980-13-01",
            "1980-02-00",
            "--1315",
            "abcd-ef-gh",
            "--03",
        ] {
            assert_eq!(PartialDate::parse(bad), None, "{bad:?}");
        }
        let no_year = PartialDate {
            year: None,
            month: 3,
            day: 5,
        };
        assert_eq!(no_year.to_value(Version::V4).0, "--0305");
        assert_eq!(no_year.to_value(Version::V3).0, "1604-03-05");
        let with_year = PartialDate {
            year: Some(980),
            ..no_year
        };
        assert_eq!(with_year.to_value(Version::V4).0, "09800305");
        assert_eq!(with_year.to_value(Version::V3).0, "0980-03-05");
    }

    #[test]
    fn labels() {
        assert_eq!(Label::from_apple("_$!<Mobile>!$_"), Label::Mobile);
        assert_eq!(Label::from_apple("_$!<IPHONE>!$_"), Label::Iphone);
        assert_eq!(Label::from_apple("_$!<HomeFAX>!$_"), Label::HomeFax);
        assert_eq!(Label::from_apple("_$!<Other>!$_"), Label::Other);
        assert_eq!(
            Label::from_apple("Ferienhaus"),
            Label::Custom("Ferienhaus".into())
        );
        let page = Label::from_apple("_$!<HomePage>!$_");
        assert_eq!(page.display(), "homepage");
        assert_eq!(page.apple_text(), "_$!<HomePage>!$_");
        assert_eq!(Label::WorkFax.apple_text(), "_$!<WorkFAX>!$_");
        assert_eq!(Label::WorkFax.api_name(), "work_fax");
        assert_eq!(Label::Iphone.api_name(), "iphone");
        assert_eq!(Label::Custom("Büro Wien".into()).api_name(), "Büro Wien");
        let types = |t: &[&str]| t.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let phone = |t: &[&str]| Label::from_types(&types(t), FieldKind::Phone);
        assert_eq!(phone(&["IPHONE", "CELL", "VOICE"]), Label::Iphone);
        assert_eq!(phone(&["home", "fax"]), Label::HomeFax);
        assert_eq!(phone(&["WORK", "FAX"]), Label::WorkFax);
        assert_eq!(phone(&["FAX"]), Label::Other);
        assert_eq!(phone(&["HOME", "CELL"]), Label::Mobile);
        assert_eq!(phone(&["voice"]), Label::Other);
        assert_eq!(
            Label::from_types(&types(&["CELL"]), FieldKind::Email),
            Label::Other
        );
        assert_eq!(
            Label::from_types(&types(&["work"]), FieldKind::Url),
            Label::Work
        );
    }

    #[test]
    fn names() {
        let mut c = Contact::default();
        let config = Config::default();
        assert_eq!(c.display_name(&config), "No Name");
        assert_eq!(c.lookup_name(), "");
        c.phones
            .push(Labeled::new(Label::Home, "030 555-0100".into()));
        assert_eq!(c.display_name(&config), "030 555-0100");
        c.organization = "Firma".into();
        assert_eq!(c.display_name(&config), "Firma");
        assert_eq!(c.lookup_name(), "Firma");
        c.name = Name {
            prefix: "Dr.".into(),
            given: " Hans\nPeter ".into(),
            middle: "K.".into(),
            family: "Muster".into(),
            suffix: String::new(),
        };
        assert_eq!(c.display_name(&config), "Dr. Hans Peter K. Muster");
        let family_first = Config {
            display_order: DisplayOrder::FamilyFirst,
            ..Config::default()
        };
        assert_eq!(c.display_name(&family_first), "Dr. Muster Hans Peter K.");
        assert_eq!(c.lookup_name(), "Hans Peter Muster");
        c.formatted_name = "\tExample, Jörg\n ".into();
        assert_eq!(c.lookup_name(), "Example, Jörg");
        assert_eq!(c.display_name(&config), "Example, Jörg");

        c.update_formatted_name(DisplayOrder::GivenFirst);
        assert_eq!(c.formatted_name, "Dr. Hans Peter K. Muster");
        c.kind = Kind::Organization;
        c.update_formatted_name(DisplayOrder::GivenFirst);
        assert_eq!(c.formatted_name, "Firma");
    }

    #[test]
    fn missing_or_odd_properties() {
        let cards = vcard_lite::parse(
            b"BEGIN:VCARD\nVERSION:3.0\nFN:\nFN:Second\nN:A;B\nN:C;D\nNOTE;LANGUAGE=de:x\n\
              BDAY:unknown\nPHOTO;VALUE=uri:https://example.org/a.jpg\nKIND:individual\n\
              X-ABDATE:garbage\nitem9.X-ABLabel:orphan\nEND:VCARD\n",
        )
        .expect("parse");
        let c = Contact::from_vcard(&cards[0]);
        assert_eq!(c.uid, "");
        assert_eq!(c.formatted_name, "Second");
        assert_eq!((c.name.family.as_str(), c.name.given.as_str()), ("A", "B"));
        assert_eq!(c.note, "");
        assert_eq!(c.birthday, None);
        assert_eq!(c.photo, None);
        assert_eq!(c.kind, Kind::Person);
        assert!(c.dates.is_empty());
        let extra: Vec<&str> = c.extra.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            extra,
            [
                "FN",
                "N",
                "NOTE",
                "BDAY",
                "PHOTO",
                "KIND",
                "X-ABDATE",
                "X-ABLABEL"
            ]
        );
    }
}
