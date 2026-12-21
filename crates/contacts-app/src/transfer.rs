//! Import and export helpers for the window that need no display: report texts,
//! export file names, reading several files into the store, and the export formats.

use contacts_core::{ImportReport, OnConflict, Store, Version};
use gettextrs::{gettext, ngettext};

/// The export formats offered in the export dialog, in dialog order.
pub const EXPORT_FORMATS: [Version; 2] = [Version::V3, Version::V4];

/// The dialog text for an export format.
pub fn format_label(version: Version) -> String {
    match version {
        Version::V3 => gettext("vCard 3.0 (Apple Contacts)"),
        Version::V4 => gettext("vCard 4.0"),
    }
}

/// One `.vcf` file picked or dropped for import.
#[derive(Debug, Clone)]
pub struct ImportFile {
    /// The file's name, used in failure messages.
    pub name: String,
    /// The file's content.
    pub bytes: Vec<u8>,
}

/// The number of distinct contacts in `files` that already exist in `store`.
pub fn count_conflicts(store: &mut Store, files: &[ImportFile]) -> usize {
    let mut uids: Vec<String> = files
        .iter()
        .flat_map(|file| store.conflicts(&file.bytes))
        .collect();
    uids.sort();
    uids.dedup();
    uids.len()
}

/// Imports every file into `store` and merges the reports. Failures name their file;
/// a file without any vCard counts as one failure.
pub fn import_files(
    store: &mut Store,
    files: &[ImportFile],
    on_conflict: OnConflict,
) -> ImportReport {
    let mut total = ImportReport::default();
    for file in files {
        let report = store.import(&file.bytes, on_conflict);
        let found =
            report.added.len() + report.replaced.len() + report.skipped.len() + report.failed.len();
        if found == 0 {
            // Translators: {} is a file name.
            total
                .failed
                .push(gettext("{}: no contacts found").replace("{}", &file.name));
        }
        total.added.extend(report.added);
        total.replaced.extend(report.replaced);
        total.skipped.extend(report.skipped);
        total.failed.extend(
            report
                .failed
                .into_iter()
                .map(|f| format!("{}: {f}", file.name)),
        );
    }
    total
}

/// The toast text for an import, e.g. "312 added, 4 updated, 1 failed".
pub fn report_summary(report: &ImportReport) -> String {
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let mut parts = Vec::new();
    let mut part = |n: usize, singular: &str, plural: &str| {
        if n > 0 {
            parts.push(ngettext(singular, plural, count(n)).replace("{}", &n.to_string()));
        }
    };
    // Translators: {} is a number of contacts.
    part(report.added.len(), "{} added", "{} added");
    // Translators: {} is a number of contacts that replaced existing ones.
    part(report.replaced.len(), "{} updated", "{} updated");
    // Translators: {} is a number of contacts that were already there and left alone.
    part(report.skipped.len(), "{} skipped", "{} skipped");
    // Translators: {} is a number of contacts that could not be imported.
    part(report.failed.len(), "{} failed", "{} failed");
    if parts.is_empty() {
        return gettext("No contacts found");
    }
    parts.join(", ")
}

/// The text of the "Details" dialog: one failure per line.
pub fn report_details(report: &ImportReport) -> String {
    report.failed.join("\n")
}

/// The UID to show after an import: the first new or updated contact.
pub fn first_imported(report: &ImportReport) -> Option<&str> {
    report
        .added
        .first()
        .or_else(|| report.replaced.first())
        .map(String::as_str)
}

/// Turns a contact name into a safe file name stem: no path separators, no control
/// characters, no leading dot, at most 100 characters.
pub fn sanitize_file_stem(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim_start_matches(['.', ' ', '-']).trim_end();
    let short: String = trimmed.chars().take(100).collect();
    short.trim_end().to_owned()
}

/// The default file name when exporting: `<Name>.vcf` for one contact, else
/// `Contacts.vcf`.
pub fn export_file_name(names: &[String]) -> String {
    let stem = match names {
        [name] => sanitize_file_stem(name),
        _ => String::new(),
    };
    if stem.is_empty() {
        format!("{}.vcf", gettext("Contacts"))
    } else {
        format!("{stem}.vcf")
    }
}

/// The heading of the export dialog.
pub fn export_heading(count: usize) -> String {
    let n = u32::try_from(count).unwrap_or(u32::MAX);
    // Translators: {} is a number of contacts.
    ngettext("Export {} Contact", "Export {} Contacts", n).replace("{}", &count.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use contacts_core::Contact;

    fn report(added: usize, replaced: usize, skipped: usize, failed: usize) -> ImportReport {
        let uids = |n: usize, p: &str| (0..n).map(|i| format!("{p}{i}")).collect();
        ImportReport {
            added: uids(added, "a"),
            replaced: uids(replaced, "r"),
            skipped: uids(skipped, "s"),
            failed: uids(failed, "f"),
            lists: Vec::new(),
        }
    }

    #[test]
    fn summaries() {
        assert_eq!(
            report_summary(&report(312, 4, 0, 1)),
            "312 added, 4 updated, 1 failed"
        );
        assert_eq!(report_summary(&report(1, 0, 0, 0)), "1 added");
        assert_eq!(report_summary(&report(0, 0, 7, 0)), "7 skipped");
        assert_eq!(report_summary(&report(0, 0, 0, 0)), "No contacts found");
        let r = report(0, 0, 0, 2);
        assert_eq!(report_details(&r), "f0\nf1");
        assert_eq!(first_imported(&report(0, 2, 0, 0)), Some("r0"));
        assert_eq!(first_imported(&report(1, 2, 0, 0)), Some("a0"));
        assert_eq!(first_imported(&report(0, 0, 1, 0)), None);
    }

    #[test]
    fn file_names() {
        assert_eq!(
            export_file_name(&["Jürgen Müller".into()]),
            "Jürgen Müller.vcf"
        );
        assert_eq!(export_file_name(&[]), "Contacts.vcf");
        assert_eq!(export_file_name(&["A".into(), "B".into()]), "Contacts.vcf");
        assert_eq!(
            export_file_name(&["AC/DC: Live?".into()]),
            "AC-DC- Live-.vcf"
        );
        assert_eq!(
            export_file_name(&["../../etc/passwd".into()]),
            "etc-passwd.vcf"
        );
        assert_eq!(export_file_name(&["  \n ".into()]), "Contacts.vcf");
        assert_eq!(export_file_name(&["Tab\tName\n".into()]), "Tab Name.vcf");
        let long = "x".repeat(300);
        assert_eq!(export_file_name(&[long]).len(), 104);
        assert_eq!(export_heading(1), "Export 1 Contact");
        assert_eq!(export_heading(3), "Export 3 Contacts");
    }

    fn fixture(name: &str) -> Vec<u8> {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/");
        std::fs::read(format!("{path}{name}")).expect("fixture")
    }

    fn load(store: &mut Store) -> Vec<Contact> {
        let (mut contacts, errors) = store.load_all();
        assert!(errors.is_empty(), "{errors:?}");
        contacts.sort_by(|a, b| a.uid.cmp(&b.uid));
        contacts
    }

    #[test]
    fn import_conflicts_and_export_round_trip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store = Store::open(dir.path().join("a")).expect("open");
        let files = vec![
            ImportFile {
                name: "apple-export.vcf".into(),
                bytes: fixture("apple-export.vcf"),
            },
            ImportFile {
                name: "v4.vcf".into(),
                bytes: fixture("v4.vcf"),
            },
            ImportFile {
                name: "notes.txt".into(),
                bytes: b"hello".to_vec(),
            },
        ];
        assert_eq!(count_conflicts(&mut store, &files), 0);
        let report = import_files(&mut store, &files, OnConflict::Replace);
        assert!(report.added.len() >= 8, "{report:?}");
        assert_eq!(report.failed.len(), 1, "{report:?}");
        assert!(report.failed[0].starts_with("notes.txt: "), "{report:?}");
        let contacts = load(&mut store);
        let with_uid = contacts.len();
        assert!(count_conflicts(&mut store, &files[..1]) > 0);

        // Skip leaves everything alone; the count stays.
        let skipped = import_files(&mut store, &files[..1], OnConflict::Skip);
        assert!(!skipped.skipped.is_empty(), "{skipped:?}");
        assert_eq!(load(&mut store).len(), with_uid + skipped.added.len());

        // Export in both formats and re-import into empty stores: same contacts.
        for (i, version) in EXPORT_FORMATS.into_iter().enumerate() {
            let mut source = Store::open(dir.path().join(format!("src{i}"))).expect("open");
            import_files(&mut source, &files[..2], OnConflict::Replace);
            let original = load(&mut source);
            let text = contacts_core::export_contacts(&original, version);
            let mut target = Store::open(dir.path().join(format!("dst{i}"))).expect("open");
            let back = import_files(
                &mut target,
                &[ImportFile {
                    name: "Contacts.vcf".into(),
                    bytes: text.into_bytes(),
                }],
                OnConflict::Replace,
            );
            assert!(back.failed.is_empty(), "{back:?}");
            let reloaded = load(&mut target);
            assert_eq!(reloaded.len(), original.len());
            for (a, b) in original.iter().zip(&reloaded) {
                assert_eq!(a.uid, b.uid);
                assert_eq!(a.name, b.name, "{version:?}");
                assert_eq!(a.phones, b.phones, "{version:?}");
                assert_eq!(a.emails, b.emails, "{version:?}");
                assert_eq!(a.addresses, b.addresses, "{version:?}");
                assert_eq!(a.birthday, b.birthday, "{version:?}");
                assert_eq!(a.note, b.note, "{version:?}");
                assert_eq!(a.photo, b.photo, "{version:?}");
                assert_eq!(a.organization, b.organization, "{version:?}");
            }
        }
    }
}
