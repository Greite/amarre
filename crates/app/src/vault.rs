//! Remembered secrets in the OS credential store: service `amarre`,
//! account `<profile-id>/password` or `<profile-id>/passphrase`.

use engine::profile::{Auth, Profile, Secret};
use engine::worker::protocol::PromptKind;
use keyring_core::{Entry, Error};
use uuid::Uuid;

pub const SERVICE: &str = "amarre";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Password,
    Passphrase,
}

impl Slot {
    /// Password → Some(Password), Key → Some(Passphrase), Agent → None.
    pub fn for_auth(auth: &Auth) -> Option<Slot> {
        match auth {
            Auth::Password => Some(Slot::Password),
            Auth::Key { .. } => Some(Slot::Passphrase),
            Auth::Agent => None,
        }
    }

    /// PromptKind::Password → Some(Password), Passphrase → Some(Passphrase), HostKey → None.
    pub fn for_prompt(kind: &PromptKind) -> Option<Slot> {
        match kind {
            PromptKind::Password => Some(Slot::Password),
            PromptKind::Passphrase { .. } => Some(Slot::Passphrase),
            PromptKind::HostKey { .. } => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Slot::Password => "password",
            Slot::Passphrase => "passphrase",
        }
    }
}

/// What a secret is bound to. `auth` includes the key path.
#[derive(Clone, Debug, PartialEq)]
pub struct Identity {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: Auth,
}

impl Identity {
    pub fn of(p: &Profile) -> Self {
        Self {
            host: p.host.clone(),
            port: p.port,
            user: p.user.clone(),
            auth: p.auth.clone(),
        }
    }
}

/// Installs the native store. Elsewhere, or on failure: warn, the vault stays inactive.
pub fn init() {
    #[cfg(target_os = "macos")]
    let native = apple_native_keyring_store::keychain::Store::new();
    #[cfg(windows)]
    let native = windows_native_keyring_store::Store::new();
    #[cfg(any(target_os = "macos", windows))]
    match native {
        Ok(s) => keyring_core::set_default_store(s),
        Err(e) => tracing::warn!("credential store unavailable: {e}"),
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    tracing::warn!("no credential store on this platform");
}

fn entry(id: Uuid, slot: Slot) -> keyring_core::Result<Entry> {
    Entry::new(SERVICE, &format!("{id}/{}", slot.name()))
}

/// NoEntry → None; any other error → warn (without the value) and None: the UI asks for the secret.
pub fn load(id: Uuid, slot: Slot) -> Option<Secret> {
    // Display only: `Error`'s Debug may carry the raw secret bytes (BadEncoding).
    match entry(id, slot).and_then(|e| e.get_password()) {
        Ok(v) => Some(Secret::new(v)),
        Err(Error::NoEntry) => None,
        Err(e) => {
            tracing::warn!("cannot read {slot:?} of profile {id} from the vault: {e}");
            None
        }
    }
}

pub fn store(id: Uuid, slot: Slot, secret: &Secret) -> keyring_core::Result<()> {
    entry(id, slot)?.set_password(secret.expose())
}

/// Both accounts of the profile; NoEntry counts as success.
pub fn forget(id: Uuid) -> keyring_core::Result<()> {
    for slot in [Slot::Password, Slot::Passphrase] {
        match entry(id, slot)?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Tests: installs `keyring_core::mock::Store` once.
#[cfg(test)]
pub(crate) fn use_mock() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| keyring_core::set_default_store(keyring_core::mock::Store::new().unwrap()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::profile::MountTarget;
    use std::path::PathBuf;

    fn profile(auth: Auth) -> Profile {
        Profile {
            id: Uuid::new_v4(),
            name: "work".into(),
            host: "example.com".into(),
            port: 22,
            user: "alice".into(),
            remote_path: "/".into(),
            mount_point: MountTarget::Path("/tmp/work".into()),
            auth,
            auto_mount: false,
            hide_macos_metadata: false,
        }
    }

    #[test]
    fn identity_covers_auth_target() {
        use_mock();
        let a = profile(Auth::Key {
            path: "/k/one".into(),
        });
        let mut b = a.clone();
        b.auth = Auth::Key {
            path: "/k/two".into(),
        };
        assert_ne!(Identity::of(&a), Identity::of(&b));

        let mut c = a.clone();
        c.name = "other".into();
        c.mount_point = MountTarget::Path("/tmp/elsewhere".into());
        assert_eq!(Identity::of(&a), Identity::of(&c));

        for change in [
            |p: &mut Profile| p.host = "other.com".into(),
            |p: &mut Profile| p.port = 2222,
            |p: &mut Profile| p.user = "bob".into(),
            |p: &mut Profile| p.auth = Auth::Password,
        ] {
            let mut d = a.clone();
            change(&mut d);
            assert_ne!(Identity::of(&a), Identity::of(&d));
        }
    }

    #[test]
    fn store_then_load() {
        use_mock();
        let id = Uuid::new_v4();
        store(id, Slot::Password, &Secret::new("hunter2".into())).unwrap();
        assert_eq!(
            load(id, Slot::Password),
            Some(Secret::new("hunter2".into()))
        );
        assert_eq!(load(id, Slot::Passphrase), None);
    }

    #[test]
    fn forget_removes_both_and_tolerates_missing() {
        use_mock();
        let id = Uuid::new_v4();
        store(id, Slot::Password, &Secret::new("pw".into())).unwrap();
        store(id, Slot::Passphrase, &Secret::new("pp".into())).unwrap();
        forget(id).unwrap();
        assert_eq!(load(id, Slot::Password), None);
        assert_eq!(load(id, Slot::Passphrase), None);
        forget(id).unwrap();
    }

    #[test]
    fn slots() {
        use_mock();
        assert_eq!(Slot::for_auth(&Auth::Password), Some(Slot::Password));
        assert_eq!(
            Slot::for_auth(&Auth::Key { path: "/k".into() }),
            Some(Slot::Passphrase)
        );
        assert_eq!(Slot::for_auth(&Auth::Agent), None);

        assert_eq!(
            Slot::for_prompt(&PromptKind::Password),
            Some(Slot::Password)
        );
        assert_eq!(
            Slot::for_prompt(&PromptKind::Passphrase {
                key_path: PathBuf::from("/k")
            }),
            Some(Slot::Passphrase)
        );
        assert_eq!(
            Slot::for_prompt(&PromptKind::HostKey {
                host: "h".into(),
                fingerprint: "f".into(),
                previous: None,
            }),
            None
        );
    }
}
