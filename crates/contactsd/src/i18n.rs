//! Translations for the few texts the daemon shows (the birthday calendar's
//! name and event titles), read from the app's compiled catalog
//! (`<localedir>/<lang>/LC_MESSAGES/contacts.mo`).
//!
//! The catalog is read in Rust (the `gettext` crate), because C gettext needs
//! `setlocale()`, which is `unsafe` to call and forbidden in this workspace. The
//! language comes from `LANGUAGE`, `LC_ALL`, `LC_MESSAGES` and `LANG`, as in C.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static CATALOG: OnceLock<gettext::Catalog> = OnceLock::new();

/// Loads the catalog for the user's language from `localedir`; without one,
/// [`tr`] returns the English text.
pub fn init(localedir: &Path) {
    let languages = languages(|name| std::env::var(name).ok());
    for path in candidates(localedir, &languages) {
        if let Ok(file) = std::fs::File::open(&path) {
            match gettext::Catalog::parse(file) {
                Ok(catalog) => {
                    let _ = CATALOG.set(catalog);
                    tracing::debug!("translations from {}", path.display());
                }
                Err(e) => tracing::warn!("cannot read {}: {e}", path.display()),
            }
            return;
        }
    }
}

/// The translation of `text`, or `text` itself.
pub fn tr(text: &str) -> String {
    match CATALOG.get() {
        Some(catalog) => catalog.gettext(text).to_owned(),
        None => text.to_owned(),
    }
}

/// The user's languages in order, like C gettext: `LANGUAGE` (a `:` list) wins
/// unless the locale is `C`/`POSIX`; the locale is the first of `LC_ALL`,
/// `LC_MESSAGES` and `LANG` that is set.
fn languages(env: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let set = |name: &str| env(name).filter(|v| !v.is_empty());
    let locale = set("LC_ALL")
        .or_else(|| set("LC_MESSAGES"))
        .or_else(|| set("LANG"))
        .unwrap_or_default();
    let plain = |l: &str| l == "C" || l == "POSIX" || l.starts_with("C.");
    if locale.is_empty() || plain(&locale) {
        return Vec::new();
    }
    let mut out: Vec<String> = set("LANGUAGE")
        .map(|list| {
            list.split(':')
                .filter(|l| !l.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    out.push(locale);
    out
}

/// `.mo` files to try: for `de_DE.UTF-8@euro`, `de_DE@euro`, `de_DE`, `de`.
fn candidates(localedir: &Path, languages: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for language in languages {
        let (base, modifier) = match language.split_once('@') {
            Some((b, m)) => (b, Some(m)),
            None => (language.as_str(), None),
        };
        let base = base.split('.').next().unwrap_or_default();
        let short = base.split('_').next().unwrap_or_default();
        let mut names = Vec::new();
        if let Some(m) = modifier {
            names.push(format!("{base}@{m}"));
        }
        names.push(base.to_owned());
        names.push(short.to_owned());
        for name in names.into_iter().filter(|n| !n.is_empty()) {
            let path = localedir.join(name).join("LC_MESSAGES/contacts.mo");
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn language_order() {
        assert_eq!(languages(env(&[("LANG", "de_DE.UTF-8")])), ["de_DE.UTF-8"]);
        assert_eq!(
            languages(env(&[
                ("LANG", "en_US.UTF-8"),
                ("LC_MESSAGES", "de_AT.UTF-8")
            ])),
            ["de_AT.UTF-8"]
        );
        assert_eq!(
            languages(env(&[("LANG", "de_DE.UTF-8"), ("LANGUAGE", "fr:de")])),
            ["fr", "de", "de_DE.UTF-8"]
        );
        assert!(languages(env(&[("LANG", "C.UTF-8"), ("LANGUAGE", "de")])).is_empty());
        assert!(languages(env(&[])).is_empty());
    }

    #[test]
    fn files() {
        let dir = Path::new("/l");
        let names: Vec<_> = candidates(dir, &["de_DE.UTF-8".into()])
            .into_iter()
            .map(|p| p.display().to_string())
            .collect();
        assert_eq!(
            names,
            [
                "/l/de_DE/LC_MESSAGES/contacts.mo",
                "/l/de/LC_MESSAGES/contacts.mo"
            ]
        );
    }
}
