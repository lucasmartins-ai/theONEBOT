//! Policy engine, DLP redactor and OS keyring.

pub mod dlp;
pub mod policy;
pub mod secrets;

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;

pub use dlp::{DlpError, DlpRedactor, RedactionResult};
pub use nexus_protocol::KeyRef;
pub use policy::is_allowed_claude_scheduled_task_skill;
pub use policy::{
    PolicyDecision, PolicyEngine, ScopeGrant, ShellRisk, classify_shell_command,
    extract_safe_shell_tokens, git_folder_operands,
};
pub use secrets::{is_secret_path, read_only_profile};

/// A secret value. `Debug`/`Display` print a fixed marker; read it with [`Secret::expose`].
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub const REDACTED: &'static str = "[REDACTED]";

    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(Self::REDACTED)
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(Self::REDACTED)
    }
}

/// Secret store failures. Never carries a secret value.
#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("no secret stored for key ref `{0}`")]
    Missing(KeyRef),
    #[error("credential store error for key ref `{key}`: {message}")]
    Backend { key: KeyRef, message: String },
}

pub type Result<T, E = SecretError> = std::result::Result<T, E>;

/// Synchronous secret storage; async callers wrap calls in `spawn_blocking`.
pub trait SecretStore: Send + Sync {
    fn get(&self, key: &KeyRef) -> Result<Secret>;
    fn set(&self, key: &KeyRef, secret: &Secret) -> Result<()>;
    fn delete(&self, key: &KeyRef) -> Result<()>;
}

/// OS credential store (macOS login Keychain, Windows Credential Manager,
/// Linux Secret Service). Service = key ref service, account = key ref account.
#[derive(Debug, Default, Clone, Copy)]
pub struct KeyringStore;

impl KeyringStore {
    fn entry(key: &KeyRef) -> Result<keyring::Entry> {
        keyring::Entry::new(key.service(), key.account()).map_err(|e| backend(key, e))
    }
}

/// Maps a keyring error without ever formatting payloads that may hold secret bytes.
fn backend(key: &KeyRef, e: keyring::Error) -> SecretError {
    use keyring::Error as E;
    let message = match e {
        E::NoEntry => return SecretError::Missing(key.clone()),
        E::BadEncoding(_) => "stored value is not valid UTF-8".to_owned(),
        E::BadDataFormat(..) => "stored value has an unexpected format".to_owned(),
        other => other.to_string(),
    };
    SecretError::Backend {
        key: key.clone(),
        message,
    }
}

// ponytail: no automated test; keyring's v1 Entry always binds the real OS store.
impl SecretStore for KeyringStore {
    fn get(&self, key: &KeyRef) -> Result<Secret> {
        Self::entry(key)?
            .get_password()
            .map(Secret)
            .map_err(|e| backend(key, e))
    }

    fn set(&self, key: &KeyRef, secret: &Secret) -> Result<()> {
        Self::entry(key)?
            .set_password(secret.expose())
            .map_err(|e| backend(key, e))
    }

    fn delete(&self, key: &KeyRef) -> Result<()> {
        match Self::entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(backend(key, e)),
        }
    }
}

/// In-process store for tests.
#[derive(Debug, Default)]
pub struct MemoryStore(Mutex<HashMap<KeyRef, Secret>>);

impl SecretStore for MemoryStore {
    fn get(&self, key: &KeyRef) -> Result<Secret> {
        let map = self.0.lock().unwrap_or_else(|p| p.into_inner());
        map.get(key)
            .cloned()
            .ok_or_else(|| SecretError::Missing(key.clone()))
    }

    fn set(&self, key: &KeyRef, secret: &Secret) -> Result<()> {
        let mut map = self.0.lock().unwrap_or_else(|p| p.into_inner());
        map.insert(key.clone(), secret.clone());
        Ok(())
    }

    fn delete(&self, key: &KeyRef) -> Result<()> {
        let mut map = self.0.lock().unwrap_or_else(|p| p.into_inner());
        map.remove(key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALUE: &str = "sk-very-secret-123";

    fn key(s: &str) -> KeyRef {
        s.parse().unwrap()
    }

    #[test]
    fn secret_never_formats_value() {
        let s = Secret::new(VALUE);
        for out in [format!("{s:?}"), format!("{s}"), format!("{:?}", Some(&s))] {
            assert!(!out.contains(VALUE), "{out}");
            assert!(out.contains(Secret::REDACTED));
        }
        assert_eq!(s.expose(), VALUE);
    }

    #[test]
    fn memory_store_roundtrip_overwrite_and_missing() {
        let store = MemoryStore::default();
        let k = key("nexus:gemini_api_key");

        let err = store.get(&k).unwrap_err();
        assert!(matches!(&err, SecretError::Missing(m) if *m == k));
        assert!(err.to_string().contains("nexus:gemini_api_key"));

        store.set(&k, &Secret::new(VALUE)).unwrap();
        assert_eq!(store.get(&k).unwrap().expose(), VALUE);
        store.set(&k, &Secret::new("v2")).unwrap();
        assert_eq!(store.get(&k).unwrap().expose(), "v2");

        assert!(matches!(
            store.get(&key("nexus:other")),
            Err(SecretError::Missing(_))
        ));
        assert!(!format!("{store:?}").contains("v2"));
    }

    #[test]
    fn store_is_object_safe_and_shareable() {
        let store: std::sync::Arc<dyn SecretStore> = std::sync::Arc::new(MemoryStore::default());
        let k = key("svc:acct");
        store.set(&k, &Secret::new(VALUE)).unwrap();
        let s2 = store.clone();
        let got = std::thread::spawn(move || s2.get(&k).unwrap())
            .join()
            .unwrap();
        assert_eq!(got.expose(), VALUE);
    }

    #[test]
    fn keyring_error_mapping_drops_secret_bytes() {
        let k = key("svc:acct");
        assert!(matches!(
            backend(&k, keyring::Error::NoEntry),
            SecretError::Missing(_)
        ));
        let e = backend(&k, keyring::Error::BadEncoding(VALUE.as_bytes().to_vec()));
        assert!(!format!("{e} {e:?}").contains(VALUE));
    }

    #[test]
    fn delete_removes_stored_secret_and_ignores_missing() {
        let store = MemoryStore::default();
        let k = key("nexus:temp_token");
        store.delete(&k).unwrap();
        store.set(&k, &Secret::new(VALUE)).unwrap();
        assert_eq!(store.get(&k).unwrap().expose(), VALUE);
        store.delete(&k).unwrap();
        assert!(matches!(store.get(&k), Err(SecretError::Missing(_))));
        store.delete(&k).unwrap();
    }
}
