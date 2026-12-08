use crate::config::Language;
use engine::error::ErrorKind;

/// "fr" if `language` is Fr, or Auto with a system locale starting with "fr"; otherwise "en".
pub fn resolve(language: Language, system: Option<&str>) -> &'static str {
    match language {
        Language::Fr => "fr",
        Language::En => "en",
        Language::Auto if system.is_some_and(|s| s.starts_with("fr")) => "fr",
        Language::Auto => "en",
    }
}

/// Sets the process-wide locale (also used by gpui-component).
pub fn apply(language: Language) {
    rust_i18n::set_locale(resolve(language, sys_locale::get_locale().as_deref()));
}

/// User-facing message for an engine error.
pub fn error_message(kind: ErrorKind) -> String {
    rust_i18n::t!(kind.i18n_key()).into_owned()
}

/// Short cause for a status line ("Failed · <cause>"): `cause.<suffix of i18n_key>`.
pub fn error_cause(kind: ErrorKind) -> String {
    rust_i18n::t!(cause_key(kind)).into_owned()
}

fn cause_key(kind: ErrorKind) -> String {
    format!("cause.{}", &kind.i18n_key()["error.".len()..])
}

/// Tests only: serializes locale-dependent tests and sets `lang` while the guard lives.
#[cfg(test)]
pub(crate) fn locale_lock(lang: Language) -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let guard = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    apply(lang);
    guard
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn flatten(prefix: &str, table: &toml::Table, out: &mut BTreeSet<String>) {
        for (k, v) in table {
            let key = if prefix.is_empty() {
                k.clone()
            } else {
                format!("{prefix}.{k}")
            };
            match v {
                toml::Value::Table(t) => flatten(&key, t, out),
                toml::Value::String(s) => {
                    assert!(!s.trim().is_empty(), "empty value for {key}");
                    out.insert(key);
                }
                other => panic!("{key}: not a string: {other:?}"),
            }
        }
    }

    fn keys(file: &str) -> BTreeSet<String> {
        let path = format!("{}/locales/{file}", env!("CARGO_MANIFEST_DIR"));
        let table: toml::Table = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut out = BTreeSet::new();
        flatten("", &table, &mut out);
        out
    }

    #[test]
    fn locales_have_same_keys() {
        let en = keys("en.toml");
        assert!(!en.is_empty());
        assert_eq!(en, keys("fr.toml"));
    }

    #[test]
    fn every_error_kind_is_translated() {
        use ErrorKind::*;
        let all = [
            AuthRejected,
            HostKeyUnknown,
            HostKeyChanged,
            Unreachable,
            RemotePathMissing,
            NotFound,
            PermissionDenied,
            AlreadyExists,
            NotEmpty,
            Unsupported,
            NoSpace,
            DiskFull,
            SessionLost,
            MountPointBusy,
            WinFspMissing,
            Io,
        ];
        // Exhaustive without wildcard: a new ErrorKind breaks compilation here.
        for kind in all {
            match kind {
                AuthRejected | HostKeyUnknown | HostKeyChanged | Unreachable
                | RemotePathMissing | NotFound | PermissionDenied | AlreadyExists | NotEmpty
                | Unsupported | NoSpace | DiskFull | SessionLost | MountPointBusy
                | WinFspMissing | Io => {}
            }
        }
        let (en, fr) = (keys("en.toml"), keys("fr.toml"));
        for kind in all {
            assert!(en.contains(kind.i18n_key()), "en lacks {}", kind.i18n_key());
            assert!(fr.contains(kind.i18n_key()), "fr lacks {}", kind.i18n_key());
            let cause = cause_key(kind);
            assert!(en.contains(&cause), "en lacks {cause}");
            assert!(fr.contains(&cause), "fr lacks {cause}");
        }
    }

    #[test]
    fn error_message_follows_locale() {
        let _fr = locale_lock(Language::Fr);
        assert!(error_message(ErrorKind::AuthRejected).starts_with("Le serveur"));
        apply(Language::En);
        assert!(error_message(ErrorKind::AuthRejected).starts_with("The server"));
    }

    #[test]
    fn resolve_rules() {
        assert_eq!(resolve(Language::Auto, Some("fr-FR")), "fr");
        assert_eq!(resolve(Language::Auto, Some("en-US")), "en");
        assert_eq!(resolve(Language::Auto, None), "en");
        assert_eq!(resolve(Language::En, Some("fr-FR")), "en");
        assert_eq!(resolve(Language::Fr, None), "fr");
    }
}
