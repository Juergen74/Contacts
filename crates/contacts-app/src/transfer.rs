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

/// Whether an import also puts the imported contacts into a new list (so a list
/// exported on the Mac, which arrives as plain contacts, can be rebuilt).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum NewList {
    /// No new list.
    #[default]
    None,
    /// One list with this name for the contacts of every file.
    Named(String),
    /// One list per file, named after the file.
    PerFile,
}

/// Imports every file into `store` and merges the reports. Failures name their file;
/// a file without any vCard counts as one failure. With `new_list`, the imported
/// contacts (added, updated or skipped because they exist) also go into new lists,
/// whose UIDs end up in [`ImportReport::lists`] next to imported lists.
pub fn import_files(
    store: &mut Store,
    files: &[ImportFile],
    on_conflict: OnConflict,
    new_list: &NewList,
) -> ImportReport {
    let mut total = ImportReport::default();
    let mut all_members: Vec<String> = Vec::new();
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
        let members: Vec<String> = report
            .added
            .iter()
            .chain(&report.replaced)
            .chain(&report.skipped)
            .cloned()
            .collect();
        match new_list {
            NewList::None => {}
            NewList::Named(_) => all_members.extend(members),
            NewList::PerFile => {
                add_new_list(store, &list_name_for_file(&file.name), &members, &mut total);
            }
        }
        total.added.extend(report.added);
        total.replaced.extend(report.replaced);
        total.skipped.extend(report.skipped);
        total.lists.extend(report.lists);
        total.failed.extend(
            report
                .failed
                .into_iter()
                .map(|f| format!("{}: {f}", file.name)),
        );
    }
    if let NewList::Named(name) = new_list {
        add_new_list(store, name, &all_members, &mut total);
    }
    total
}

/// Creates a list named `name` (made unique) holding `members`; nothing if there
/// are no members. Failures go into the report.
fn add_new_list(store: &mut Store, name: &str, members: &[String], report: &mut ImportReport) {
    if members.is_empty() {
        return;
    }
    let existing: Vec<String> = store.groups().into_iter().map(|g| g.name).collect();
    let name = unique_list_name(&existing, name);
    let result = store
        .create_group(&name)
        .and_then(|group| store.add_to_group(&group.uid, members).map(|_| group));
    match result {
        Ok(group) => report.lists.push(group.uid),
        Err(err) => report.failed.push(format!("{name}: {err}")),
    }
}

/// The name of the list made from an imported file: the file name without its
/// `.vcf` or `.vcard` ending ("Familie.vcf" → "Familie").
pub fn list_name_for_file(file_name: &str) -> String {
    let lower = file_name.to_lowercase();
    let stem = [".vcf", ".vcard"]
        .iter()
        .find(|ext| lower.ends_with(*ext))
        .map_or(file_name, |ext| &file_name[..file_name.len() - ext.len()]);
    let stem = stem.trim();
    if stem.is_empty() {
        gettext("Imported Contacts")
    } else {
        stem.to_owned()
    }
}

/// `base`, or `base 2`, `base 3` … if a list in `existing` already has that name
/// (compared without case and accents).
pub fn unique_list_name(existing: &[String], base: &str) -> String {
    let base = base.trim();
    let taken = |name: &str| {
        let folded = contacts_core::fold(name);
        existing.iter().any(|e| contacts_core::fold(e) == folded)
    };
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|name| !taken(name))
        .unwrap_or_else(|| base.to_owned())
}

/// The number of contacts in `files` (lists not counted).
pub fn count_contacts(files: &[ImportFile]) -> usize {
    files
        .iter()
        .map(|f| contacts_core::count_contact_cards(&f.bytes))
        .sum()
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
    // Translators: {} is a number of lists that were imported or created.
    part(report.lists.len(), "{} list", "{} lists");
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
        let report = import_files(&mut store, &files, OnConflict::Replace, &NewList::None);
        assert!(report.added.len() >= 8, "{report:?}");
        assert_eq!(report.failed.len(), 1, "{report:?}");
        assert!(report.failed[0].starts_with("notes.txt: "), "{report:?}");
        let contacts = load(&mut store);
        let with_uid = contacts.len();
        assert!(count_conflicts(&mut store, &files[..1]) > 0);

        // Skip leaves everything alone; the count stays.
        let skipped = import_files(&mut store, &files[..1], OnConflict::Skip, &NewList::None);
        assert!(!skipped.skipped.is_empty(), "{skipped:?}");
        assert_eq!(load(&mut store).len(), with_uid + skipped.added.len());

        // Export in both formats and re-import into empty stores: same contacts.
        for (i, version) in EXPORT_FORMATS.into_iter().enumerate() {
            let mut source = Store::open(dir.path().join(format!("src{i}"))).expect("open");
            import_files(
                &mut source,
                &files[..2],
                OnConflict::Replace,
                &NewList::None,
            );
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
                &NewList::None,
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

    #[test]
    fn list_names() {
        assert_eq!(list_name_for_file("Familie.vcf"), "Familie");
        assert_eq!(list_name_for_file("Arbeit.VCF"), "Arbeit");
        assert_eq!(list_name_for_file("Verein 2024.vcard"), "Verein 2024");
        assert_eq!(list_name_for_file("notes"), "notes");
        assert_eq!(list_name_for_file(".vcf"), "Imported Contacts");
        let existing = vec!["Familie".to_owned(), "familie 2".to_owned()];
        assert_eq!(unique_list_name(&existing, "Arbeit"), "Arbeit");
        assert_eq!(unique_list_name(&existing, "FAMILIE"), "FAMILIE 3");
        assert_eq!(unique_list_name(&[], " Untitled List "), "Untitled List");
    }

    #[test]
    fn import_into_new_lists() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store = Store::open(dir.path().join("a")).expect("open");
        let apple = ImportFile {
            name: "Familie.vcf".into(),
            bytes: fixture("apple-export.vcf"),
        };
        let v4 = ImportFile {
            name: "Arbeit.vcf".into(),
            bytes: fixture("v4.vcf"),
        };
        let both = [apple.clone(), v4.clone()];
        assert_eq!(
            count_contacts(&both),
            contacts_core::count_contact_cards(&apple.bytes)
                + contacts_core::count_contact_cards(&v4.bytes)
        );

        // One list per file, named after the file.
        let report = import_files(&mut store, &both, OnConflict::Replace, &NewList::PerFile);
        assert!(report.failed.is_empty(), "{report:?}");
        assert_eq!(report.lists.len(), 2, "{report:?}");
        assert!(report_summary(&report).ends_with(", 2 lists"), "{report:?}");
        let loaded = store.load();
        let names: Vec<&str> = loaded.groups.iter().map(|g| g.name.as_str()).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, ["Arbeit", "Familie"]);
        let familie = loaded
            .groups
            .iter()
            .find(|g| g.name == "Familie")
            .expect("list");
        assert_eq!(
            familie.members.len(),
            contacts_core::count_contact_cards(&apple.bytes)
        );

        // Again with one named list: the existing contacts (skipped) go in too, and
        // the name is made unique.
        let report = import_files(
            &mut store,
            std::slice::from_ref(&apple),
            OnConflict::Skip,
            &NewList::Named("Familie".into()),
        );
        assert!(report.added.is_empty(), "{report:?}");
        assert_eq!(report.lists.len(), 1);
        let loaded = store.load();
        let again = loaded.group(&report.lists[0]).expect("new list");
        assert_eq!(again.name, "Familie 2");
        assert_eq!(again.members.len(), familie.members.len());

        // A file without contacts makes no list.
        let report = import_files(
            &mut store,
            &[ImportFile {
                name: "Leer.vcf".into(),
                bytes: b"nothing".to_vec(),
            }],
            OnConflict::Replace,
            &NewList::PerFile,
        );
        assert!(report.lists.is_empty(), "{report:?}");
        assert_eq!(store.groups().len(), 3);
    }
}
