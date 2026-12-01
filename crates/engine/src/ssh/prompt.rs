use std::path::PathBuf;

use crate::profile::Secret;

/// What a secret prompt asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretKind {
    Password,
    Passphrase { key_path: PathBuf },
}

/// User interaction needed while connecting.
pub trait Prompter: Send + Sync {
    /// Trust `fingerprint` (`SHA256:…`) for `host`? `previous` is the recorded one when the key changed.
    fn confirm_host_key(
        &self,
        host: &str,
        fingerprint: &str,
        previous: Option<&str>,
    ) -> impl Future<Output = bool> + Send;
    /// `None` means the user cancelled.
    fn ask_secret(&self, kind: SecretKind) -> impl Future<Output = Option<Secret>> + Send;
}
