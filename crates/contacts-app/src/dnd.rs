//! Dragging contacts out of the window as `.vcf` files (into Nemo, Thunderbird, …).
//!
//! The file is written to a private folder in `$XDG_RUNTIME_DIR` (mode 700, file mode
//! 600, cleared at the next drag and when the app quits), because a drop target such
//! as a file manager needs a real file to copy.

use crate::transfer;
use adw::prelude::*;
use contacts_core::{Contact, Version};
use gtk::{gdk, gio, glib};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The folder that holds the files of the current drag.
pub fn drag_dir() -> PathBuf {
    glib::user_runtime_dir().join(format!("contacts-drag-{}", std::process::id()))
}

/// Removes the files of earlier drags.
pub fn clear_drag_dir() {
    let dir = drag_dir();
    if dir.exists() {
        if let Err(err) = std::fs::remove_dir_all(&dir) {
            tracing::warn!("cannot clear {}: {err}", dir.display());
        }
    }
}

/// Writes `contacts` as one vCard 3.0 file named after them into a fresh drag folder.
pub fn write_drag_file(
    dir: &Path,
    contacts: &[Contact],
    names: &[String],
) -> std::io::Result<PathBuf> {
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let path = dir.join(transfer::export_file_name(names));
    let text = contacts_core::export_contacts(contacts, Version::V3);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    std::io::Write::write_all(&mut file, text.as_bytes())?;
    Ok(path)
}

/// Makes `widget` draggable: on drag, `contacts()` says what to drag (contacts and
/// their display names); nothing is dragged if it returns no contacts.
pub fn add_drag_source(
    widget: &impl IsA<gtk::Widget>,
    contacts: impl Fn() -> (Vec<Contact>, Vec<String>) + 'static,
) {
    let source = gtk::DragSource::new();
    source.set_actions(gdk::DragAction::COPY);
    source.connect_prepare(move |_, _, _| {
        let (contacts, names) = contacts();
        if contacts.is_empty() {
            return None;
        }
        let path = match write_drag_file(&drag_dir(), &contacts, &names) {
            Ok(path) => path,
            Err(err) => {
                tracing::error!("cannot write the dragged contact file: {err}");
                return None;
            }
        };
        let file = gio::File::for_path(&path);
        let list = gdk::FileList::from_array(std::slice::from_ref(&file));
        Some(gdk::ContentProvider::new_union(&[
            gdk::ContentProvider::for_value(&list.to_value()),
            gdk::ContentProvider::for_value(&file.to_value()),
        ]))
    });
    source.connect_drag_begin(|source, _| {
        if let Some(widget) = source.widget() {
            let icon = gtk::WidgetPaintable::new(Some(&widget));
            source.set_icon(Some(&icon), 0, 0);
        }
    });
    widget.add_controller(source);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_file_is_private_and_valid() {
        let dir = tempfile::tempdir().expect("tempdir");
        let drag = dir.path().join("drag");
        let contact = Contact {
            uid: "u1".into(),
            formatted_name: "Anna Beispiel".into(),
            ..Default::default()
        };
        let path = write_drag_file(
            &drag,
            std::slice::from_ref(&contact),
            &["Anna Beispiel".into()],
        )
        .expect("written");
        assert_eq!(
            path.file_name().and_then(|n| n.to_str()),
            Some("Anna Beispiel.vcf")
        );
        let mode = |p: &Path| std::fs::metadata(p).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(&drag), 0o700);
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.starts_with("BEGIN:VCARD\r\nVERSION:3.0\r\n"), "{text}");
        assert!(text.contains("FN:Anna Beispiel"), "{text}");

        // A second drag replaces the first file.
        let other = Contact {
            uid: "u2".into(),
            formatted_name: "Bert".into(),
            ..Default::default()
        };
        let second =
            write_drag_file(&drag, &[contact, other], &["A".into(), "B".into()]).expect("written");
        assert!(!path.exists());
        assert_eq!(
            second.file_name().and_then(|n| n.to_str()),
            Some("Contacts.vcf")
        );
    }
}
