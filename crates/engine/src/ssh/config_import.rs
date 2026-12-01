//! Import of concrete hosts from an OpenSSH client config.

use std::path::PathBuf;

use ssh2_config::{ParseRule, SshConfig};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedHost {
    pub alias: String,
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
    pub identity_file: Option<PathBuf>,
}

/// Concrete `Host` aliases of `text`, with params merged as `ssh` would
/// (`Host *` defaults included). Lines with a wildcard or a negation are
/// skipped; a parse error yields an empty list. `~` is expanded by the parser.
pub fn import_ssh_config(text: &str) -> Vec<ImportedHost> {
    let Ok(config) =
        SshConfig::default().parse(&mut text.as_bytes(), ParseRule::ALLOW_UNKNOWN_FIELDS)
    else {
        return Vec::new();
    };
    let concrete = |p: &str| !p.contains(['*', '?', '!']);
    config
        .get_hosts()
        .iter()
        .filter(|h| h.pattern.iter().all(|c| !c.negated && concrete(&c.pattern)))
        .flat_map(|h| &h.pattern)
        .map(|c| {
            let p = config.query(&c.pattern);
            ImportedHost {
                host: p.host_name.unwrap_or_else(|| c.pattern.clone()),
                port: p.port.unwrap_or(22),
                user: p.user,
                identity_file: p.identity_file.and_then(|f| f.into_iter().next()),
                alias: c.pattern.clone(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CFG: &str = "Host web\n  HostName web1.example.com\n  User deploy\n  Port 2222\n  IdentityFile ~/.ssh/id_web\nHost *.internal\n  User ops\nHost nas\n";

    fn aliases(text: &str) -> Vec<String> {
        import_ssh_config(text)
            .into_iter()
            .map(|h| h.alias)
            .collect()
    }

    #[test]
    fn imports_concrete_hosts_only() {
        let hosts = import_ssh_config(CFG);
        assert_eq!(
            hosts.iter().map(|h| h.alias.as_str()).collect::<Vec<_>>(),
            ["web", "nas"]
        );
        let web = &hosts[0];
        assert_eq!(
            (web.host.as_str(), web.port, web.user.as_deref()),
            ("web1.example.com", 2222, Some("deploy"))
        );
        let id = web.identity_file.as_ref().unwrap();
        assert!(id.ends_with(".ssh/id_web"));
        assert!(!id.starts_with("~"));
        assert_eq!((hosts[1].host.as_str(), hosts[1].port), ("nas", 22));
    }

    #[test]
    fn garbage_yields_empty() {
        assert!(import_ssh_config("\u{0}\u{1}not a config").is_empty());
    }

    #[test]
    fn two_aliases_on_one_line() {
        assert_eq!(aliases("Host a b\n  Port 2200\n"), ["a", "b"]);
        assert!(
            import_ssh_config("Host a b\n  Port 2200\n")
                .iter()
                .all(|h| h.port == 2200)
        );
    }

    #[test]
    fn negated_host_line_is_skipped() {
        assert_eq!(aliases("Host a !b\n  User x\nHost c\n"), ["c"]);
    }
}
