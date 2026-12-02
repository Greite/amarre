use engine::worker::Mode;
use std::ffi::OsString;
use uuid::Uuid;

#[derive(Debug, PartialEq)]
pub enum Cli {
    Worker(Mode),
    App { background: bool },
    Invalid,
}

/// `args` without argv[0]. `--mount|--test <uuid>` → `Worker`; nothing → `App { background: false }`;
/// `--background` alone → `App { background: true }`; anything else → `Invalid`.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Cli {
    let args: Vec<OsString> = args.into_iter().collect();
    let strs: Option<Vec<&str>> = args.iter().map(|a| a.to_str()).collect();
    match strs.as_deref() {
        Some([]) => Cli::App { background: false },
        Some(["--background"]) => Cli::App { background: true },
        Some([flag @ ("--mount" | "--test"), id]) => match Uuid::parse_str(id) {
            Ok(id) if *flag == "--mount" => Cli::Worker(Mode::Mount(id)),
            Ok(id) => Cli::Worker(Mode::Test(id)),
            Err(_) => Cli::Invalid,
        },
        _ => Cli::Invalid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::worker::Mode;
    use std::ffi::OsString;
    use uuid::Uuid;

    fn p(args: &[&str]) -> Cli {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn worker_flags() {
        let id = Uuid::new_v4();
        let s = id.to_string();
        assert_eq!(p(&["--mount", &s]), Cli::Worker(Mode::Mount(id)));
        assert_eq!(p(&["--test", &s]), Cli::Worker(Mode::Test(id)));
    }

    #[test]
    fn app_modes() {
        assert_eq!(p(&[]), Cli::App { background: false });
        assert_eq!(p(&["--background"]), Cli::App { background: true });
    }

    #[test]
    fn invalid_args() {
        let s = Uuid::new_v4().to_string();
        for args in [
            &["--mount"][..],
            &["--mount", "pas-un-uuid"],
            &["--mount", &s, "x"],
            &["--nope"],
            &["--background", "x"],
        ] {
            assert_eq!(p(args), Cli::Invalid, "{args:?}");
        }
    }
}
