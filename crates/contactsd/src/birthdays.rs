//! Birthdays and anniversaries of the contacts as iCalendar events, for the
//! local CalDAV calendar in [`crate::caldav`].
//!
//! Every event is an all-day event that repeats each year. Calendar apps such
//! as Clockenstein (Linux Mint 27) don't expand repeating events themselves, so
//! [`Event::instances_ics`] gives the single days in a date range; the server
//! sends those when a client asks for a time range.

use contacts_core::{days_in_month, Config, Contact, Label};

/// Apple's label of an anniversary (`X-ABLabel`).
const ANNIVERSARY_LABEL: &str = "_$!<Anniversary>!$_";
/// Placeholder start year for dates without a year (Apple's choice too).
const NO_YEAR_START: i32 = 1604;
/// A fixed `DTSTAMP`, so an unchanged event keeps its bytes and its ETag.
const DTSTAMP: &str = "20000101T000000Z";

/// What the event is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The contact's birthday.
    Birthday,
    /// An anniversary (a date labelled "Anniversary").
    Anniversary,
}

/// One yearly event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// The iCalendar UID, also the resource name (without `.ics`).
    pub uid: String,
    /// The title, such as "Anna Muster's Birthday".
    pub summary: String,
    /// What the event is about.
    pub kind: Kind,
    /// The year of the first occurrence, `None` when not known.
    pub year: Option<i32>,
    /// Month, 1–12.
    pub month: u8,
    /// Day of month.
    pub day: u8,
}

/// A calendar day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day {
    /// Year.
    pub year: i32,
    /// Month, 1–12.
    pub month: u8,
    /// Day of month.
    pub day: u8,
}

impl Day {
    /// Parses the date part of an iCalendar date or date-time (`20261221`,
    /// `20261221T230000Z`).
    pub fn parse(text: &str) -> Option<Day> {
        let digits = text.trim().get(..8)?;
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let day = Day {
            year: digits[..4].parse().ok()?,
            month: digits[4..6].parse().ok()?,
            day: digits[6..8].parse().ok()?,
        };
        let valid = (1..=12).contains(&day.month)
            && day.day >= 1
            && day.day <= days_in_month(day.month, Some(day.year));
        valid.then_some(day)
    }

    /// The next day.
    pub fn next(self) -> Day {
        if self.day < days_in_month(self.month, Some(self.year)) {
            Day {
                day: self.day + 1,
                ..self
            }
        } else if self.month < 12 {
            Day {
                month: self.month + 1,
                day: 1,
                ..self
            }
        } else {
            Day {
                year: self.year + 1,
                month: 1,
                day: 1,
            }
        }
    }

    fn ical(self) -> String {
        format!("{:04}{:02}{:02}", self.year, self.month, self.day)
    }
}

/// The events for `contacts`. `birthday` and `anniversary` turn a contact's
/// name into the event title (they translate it).
pub fn events(
    contacts: &[Contact],
    config: &Config,
    birthday: impl Fn(&str) -> String,
    anniversary: impl Fn(&str) -> String,
) -> Vec<Event> {
    let mut events = Vec::new();
    for contact in contacts {
        let name = contact.display_name(config);
        if let Some(date) = contact.birthday {
            events.extend(Event::new(
                format!("{}-birthday", contact.uid),
                birthday(&name),
                Kind::Birthday,
                date,
            ));
        }
        let anniversaries = contact
            .dates
            .iter()
            .filter(|d| matches!(&d.label, Label::Custom(l) if l == ANNIVERSARY_LABEL));
        for (n, date) in anniversaries.enumerate() {
            let uid = if n == 0 {
                format!("{}-anniversary", contact.uid)
            } else {
                format!("{}-anniversary-{}", contact.uid, n + 1)
            };
            events.extend(Event::new(
                uid,
                anniversary(&name),
                Kind::Anniversary,
                date.value,
            ));
        }
    }
    events.sort_by(|a, b| a.uid.cmp(&b.uid));
    events
}

impl Event {
    /// The event, or `None` for a day that no year has (such as April 31).
    fn new(
        uid: String,
        summary: String,
        kind: Kind,
        date: contacts_core::PartialDate,
    ) -> Option<Event> {
        let valid = (1..=12).contains(&date.month)
            && date.day >= 1
            && date.day <= days_in_month(date.month, date.year);
        valid.then_some(Event {
            uid,
            summary,
            kind,
            year: date.year,
            month: date.month,
            day: date.day,
        })
    }

    fn leap_day(&self) -> bool {
        self.month == 2 && self.day == 29
    }

    /// The first day of the event.
    fn start(&self) -> Day {
        Day {
            year: self.year.unwrap_or(NO_YEAR_START),
            month: self.month,
            day: self.day,
        }
    }

    /// The day of the event in `year` (February 28 for February 29 in other
    /// years), `None` before the first year.
    fn in_year(&self, year: i32) -> Option<Day> {
        if year < self.start().year {
            return None;
        }
        let day = if self.leap_day() {
            days_in_month(2, Some(year))
        } else {
            self.day
        };
        Some(Day {
            year,
            month: self.month,
            day,
        })
    }

    /// The repeating event as a whole iCalendar object.
    pub fn ics(&self) -> String {
        let start = self.start();
        let rule = if self.leap_day() {
            // The last day of February: the 29th in leap years, else the 28th.
            "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=-1"
        } else {
            "FREQ=YEARLY"
        };
        let mut out = header();
        self.vevent(&mut out, start, None, Some(rule));
        out.push_str("END:VCALENDAR\r\n");
        out
    }

    /// The single days of the event from `from` through `to` (both included),
    /// as one iCalendar object of instances with `RECURRENCE-ID`; `None` if no
    /// day falls in the range.
    pub fn instances_ics(&self, from: Day, to: Day) -> Option<String> {
        let mut out = header();
        let mut any = false;
        for year in from.year..=to.year {
            let Some(day) = self.in_year(year) else {
                continue;
            };
            if day < from || day > to {
                continue;
            }
            // The occurrence's original date: the 29th only exists in leap years.
            let recurrence = Day {
                day: if self.leap_day() { day.day } else { self.day },
                ..day
            };
            self.vevent(&mut out, day, Some(recurrence), None);
            any = true;
        }
        out.push_str("END:VCALENDAR\r\n");
        any.then_some(out)
    }

    fn vevent(&self, out: &mut String, start: Day, recurrence: Option<Day>, rule: Option<&str>) {
        let mut line = |text: String| push_folded(out, &text);
        line("BEGIN:VEVENT".into());
        line(format!("UID:{}", escape(&self.uid)));
        line(format!("DTSTAMP:{DTSTAMP}"));
        if let Some(recurrence) = recurrence {
            line(format!("RECURRENCE-ID;VALUE=DATE:{}", recurrence.ical()));
        }
        line(format!("DTSTART;VALUE=DATE:{}", start.ical()));
        line(format!("DTEND;VALUE=DATE:{}", start.next().ical()));
        if let Some(rule) = rule {
            line(format!("RRULE:{rule}"));
        }
        line(format!("SUMMARY:{}", escape(&self.summary)));
        let category = match self.kind {
            Kind::Birthday => "BIRTHDAY",
            Kind::Anniversary => "ANNIVERSARY",
        };
        line(format!("CATEGORIES:{category}"));
        line("TRANSP:TRANSPARENT".into());
        line("CLASS:PRIVATE".into());
        line("END:VEVENT".into());
    }
}

fn header() -> String {
    "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Contacts//Birthdays//EN\r\nCALSCALE:GREGORIAN\r\n"
        .to_owned()
}

/// Escapes an iCalendar TEXT value.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Appends `line` folded at 75 octets (RFC 5545 3.1), never inside a character.
fn push_folded(out: &mut String, line: &str) {
    let mut width = 0;
    for c in line.chars() {
        if width + c.len_utf8() > 75 {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(c);
        width += c.len_utf8();
    }
    out.push_str("\r\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use contacts_core::{Labeled, PartialDate};

    fn contact(uid: &str, name: &str, birthday: Option<PartialDate>) -> Contact {
        Contact {
            uid: uid.into(),
            formatted_name: name.into(),
            birthday,
            ..Contact::default()
        }
    }

    fn date(year: Option<i32>, month: u8, day: u8) -> PartialDate {
        PartialDate { year, month, day }
    }

    fn day(year: i32, month: u8, day: u8) -> Day {
        Day { year, month, day }
    }

    fn all(contacts: &[Contact]) -> Vec<Event> {
        events(
            contacts,
            &Config::default(),
            |n| format!("{n}'s Birthday"),
            |n| format!("{n}'s Anniversary"),
        )
    }

    #[test]
    fn birthdays_and_anniversaries() {
        let mut dora = contact("d", "Dora", None);
        dora.dates = vec![
            Labeled {
                label: Label::Custom(ANNIVERSARY_LABEL.into()),
                value: date(Some(2010), 6, 12),
                preferred: false,
                params: vec![],
                related: vec![],
            },
            Labeled {
                label: Label::Other,
                value: date(Some(2011), 1, 2),
                preferred: false,
                params: vec![],
                related: vec![],
            },
        ];
        let list = all(&[
            contact("a", "Anna Muster", Some(date(Some(1980), 4, 1))),
            contact("b", "No Date", None),
            contact("c", "Bad Date", Some(date(None, 4, 31))),
            dora,
        ]);
        let titles: Vec<_> = list
            .iter()
            .map(|e| (e.uid.as_str(), e.summary.as_str()))
            .collect();
        assert_eq!(
            titles,
            [
                ("a-birthday", "Anna Muster's Birthday"),
                ("d-anniversary", "Dora's Anniversary")
            ]
        );
    }

    #[test]
    fn ics_of_the_repeating_event() {
        let list = all(&[contact("a", "Anna; Muster", Some(date(Some(1980), 4, 1)))]);
        let ics = list[0].ics();
        assert!(ics.contains("UID:a-birthday\r\n"), "{ics}");
        assert!(ics.contains("DTSTART;VALUE=DATE:19800401\r\n"), "{ics}");
        assert!(ics.contains("DTEND;VALUE=DATE:19800402\r\n"), "{ics}");
        assert!(ics.contains("RRULE:FREQ=YEARLY\r\n"), "{ics}");
        assert!(
            ics.contains("SUMMARY:Anna\\; Muster's Birthday\r\n"),
            "{ics}"
        );
        assert!(ics.ends_with("END:VEVENT\r\nEND:VCALENDAR\r\n"));

        let no_year = all(&[contact("b", "B", Some(date(None, 12, 31)))]);
        let ics = no_year[0].ics();
        assert!(ics.contains("DTSTART;VALUE=DATE:16041231\r\n"), "{ics}");
        assert!(ics.contains("DTEND;VALUE=DATE:16050101\r\n"), "{ics}");
        let leap = all(&[contact("c", "C", Some(date(Some(1996), 2, 29)))]);
        assert!(leap[0]
            .ics()
            .contains("RRULE:FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=-1\r\n"));
    }

    #[test]
    fn instances_in_a_range() {
        let list = all(&[contact("a", "A", Some(date(Some(2025), 4, 1)))]);
        let ics = list[0]
            .instances_ics(day(2024, 1, 1), day(2027, 4, 1))
            .expect("some");
        assert!(!ics.contains("2024"), "before the birth year: {ics}");
        assert!(
            ics.contains("RECURRENCE-ID;VALUE=DATE:20250401\r\nDTSTART;VALUE=DATE:20250401\r\n")
        );
        assert!(ics.contains("DTSTART;VALUE=DATE:20260401\r\n"));
        assert!(ics.contains("DTSTART;VALUE=DATE:20270401\r\n"));
        assert!(!ics.contains("RRULE"));
        assert_eq!(
            list[0].instances_ics(day(2026, 4, 2), day(2027, 3, 31)),
            None
        );

        let leap = all(&[contact("c", "C", Some(date(None, 2, 29)))]);
        let ics = leap[0]
            .instances_ics(day(2027, 1, 1), day(2028, 12, 31))
            .expect("some");
        assert!(ics.contains("RECURRENCE-ID;VALUE=DATE:20270228\r\nDTSTART;VALUE=DATE:20270228\r\nDTEND;VALUE=DATE:20270301\r\n"), "{ics}");
        assert!(
            ics.contains("DTSTART;VALUE=DATE:20280229\r\nDTEND;VALUE=DATE:20280301\r\n"),
            "{ics}"
        );
    }

    #[test]
    fn days() {
        assert_eq!(Day::parse("20261221T230000Z"), Some(day(2026, 12, 21)));
        assert_eq!(Day::parse("20260229"), None);
        assert_eq!(Day::parse("2026"), None);
        assert_eq!(day(2026, 12, 31).next(), day(2027, 1, 1));
        assert_eq!(day(2028, 2, 28).next(), day(2028, 2, 29));
    }

    #[test]
    fn folding() {
        let mut out = String::new();
        push_folded(&mut out, &format!("SUMMARY:{}", "ä".repeat(40)));
        for line in out.split("\r\n") {
            assert!(line.len() <= 75, "{line:?}");
        }
        assert_eq!(
            out.replace("\r\n ", ""),
            format!("SUMMARY:{}\r\n", "ä".repeat(40))
        );
    }
}
