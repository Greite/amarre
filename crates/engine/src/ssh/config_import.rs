//! Import of concrete hosts from an OpenSSH client config.

use std::collections::HashSet;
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
/// skipped, `Match` blocks ignored, duplicate aliases keep their first
/// occurrence; a parse error yields an empty list. `~` is expanded by the parser.
pub fn import_ssh_config(text: &str) -> Vec<ImportedHost> {
    let text = strip_match_blocks(text);
    let Ok(config) =
        SshConfig::default().parse(&mut text.as_bytes(), ParseRule::ALLOW_UNKNOWN_FIELDS)
    else {
        return Vec::new();
    };
    let concrete = |p: &str| !p.contains(['*', '?', '!']);
    let mut seen = HashSet::new();
    config
        .get_hosts()
        .iter()
        .filter(|h| h.pattern.iter().all(|c| !c.negated && concrete(&c.pattern)))
        .flat_map(|h| &h.pattern)
        .filter(|c| seen.insert(c.pattern.as_str()))
        .map(|c| {
            let alias = &c.pattern;
            let p = config.query(alias);
            ImportedHost {
                host: p
                    .host_name
                    .map_or_else(|| alias.clone(), |h| expand_host_tokens(&h, alias)),
                port: p.port.unwrap_or(22),
                user: p.user,
                identity_file: p.identity_file.and_then(|f| f.into_iter().next()),
                alias: alias.clone(),
            }
        })
        .collect()
}

/// ssh2-config does not know `Match`: with unknown fields allowed, a `Match`
/// body would be merged into the preceding `Host`. Drop every line from a
/// `Match` keyword up to the next `Host` keyword.
fn strip_match_blocks(text: &str) -> String {
    let mut in_match = false;
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let keyword = line
            .trim_start()
            .split(|c: char| c.is_whitespace() || c == '=')
            .next()
            .unwrap_or("");
        if keyword.eq_ignore_ascii_case("match") {
            in_match = true;
        } else if keyword.eq_ignore_ascii_case("host") {
            in_match = false;
        }
        if !in_match {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Expands the `HostName` tokens `%h` (the alias) and `%%`; other tokens are kept.
fn expand_host_tokens(host_name: &str, alias: &str) -> String {
    let mut out = String::with_capacity(host_name.len());
    let mut chars = host_name.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('h') => out.push_str(alias),
            Some('%') => out.push('%'),
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }
    out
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

    #[test]
    fn match_block_does_not_leak_into_preceding_host() {
        let cfg = "Host web\n  User deploy\nMatch host *.corp\n  User ops\n  HostName 10.0.0.1\nmatch=all\n  Port 1\nHost nas\n";
        let hosts = import_ssh_config(cfg);
        assert_eq!(hosts.len(), 2);
        let web = &hosts[0];
        assert_eq!(
            (
                web.alias.as_str(),
                web.host.as_str(),
                web.port,
                web.user.as_deref()
            ),
            ("web", "web", 22, Some("deploy"))
        );
        assert_eq!((hosts[1].alias.as_str(), hosts[1].port), ("nas", 22));
    }

    #[test]
    fn hostname_tokens_are_expanded() {
        let hosts =
            import_ssh_config("Host a\n  HostName %h.example.com\nHost b\n  HostName x%%%h\n");
        assert_eq!(hosts[0].host, "a.example.com");
        assert_eq!(hosts[1].host, "x%b");
    }

    #[test]
    fn duplicate_aliases_keep_first() {
        assert_eq!(
            aliases("Host a\n  Port 1\nHost a b\n  Port 2\n"),
            ["a", "b"]
        );
    }

    #[test]
    fn parse_error_yields_empty() {
        assert!(import_ssh_config("Host a\n  Port x\n").is_empty());
    }

    #[test]
    fn inherits_wildcard_defaults() {
        let hosts = import_ssh_config("Host a\nHost *\n  User u\n");
        assert_eq!(hosts[0].user.as_deref(), Some("u"));
    }
}
