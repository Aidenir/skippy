use std::fmt;
use std::io::ErrorKind;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use skipper_protocol::Timestamp;

use crate::identity::write_private;
use crate::paths::DataDir;

/// A Linear API key. It can only be printed on purpose.
#[derive(Clone, PartialEq, Eq)]
pub struct Key(String);

impl Key {
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        let is_valid = !text.is_empty() && text.chars().all(|c| c.is_ascii_graphic());
        is_valid.then(|| Self(text.to_owned()))
    }

    pub(super) fn secret(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key")
    }
}

/// Whose key it is. This is what apps and the command line may show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub workspace: String,
    pub user: String,
    pub connected_at: Timestamp,
}

/// Where the key is kept: the Keychain on a Mac, and a file only the user can read
/// elsewhere. The account is a file of its own, so that showing it never needs the key.
#[derive(Debug, Clone)]
pub struct Keys {
    account: PathBuf,
    vault: vault::Vault,
}

impl Keys {
    pub fn new(dir: &DataDir) -> Self {
        Self {
            account: dir.linear_account(),
            vault: vault::Vault::new(dir),
        }
    }

    pub fn save(&self, key: &Key, account: &Account) -> Result<()> {
        self.vault.save(key.secret())?;
        // Last, because a new account tells a running server to read the key again.
        write_private(&self.account, &serde_json::to_string(account)?)
    }

    pub fn account(&self) -> Result<Option<Account>> {
        match std::fs::read(&self.account) {
            Ok(text) => Ok(Some(serde_json::from_slice(&text)?)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Can wait for the user, because a Mac may ask them to allow it.
    pub fn key(&self) -> Result<Key> {
        let text = self.vault.read().context("could not read the Linear key")?;
        Key::new(&text).context("the saved Linear key is damaged")
    }

    pub fn remove(&self) -> Result<()> {
        self.vault.remove()?;
        match std::fs::remove_file(&self.account) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }
}

#[cfg(target_os = "macos")]
mod vault {
    use anyhow::{Context, Result};
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };

    use crate::paths::DataDir;

    const SERVICE: &str = "Skipper Linear key";
    const NOT_FOUND: i32 = -25300;

    #[derive(Debug, Clone)]
    pub struct Vault {
        /// The data folder, so that two servers on one Mac keep their own keys.
        account: String,
    }

    impl Vault {
        pub fn new(dir: &DataDir) -> Self {
            Self {
                account: dir.linear_key().to_string_lossy().into_owned(),
            }
        }

        pub fn save(&self, key: &str) -> Result<()> {
            set_generic_password(SERVICE, &self.account, key.as_bytes())
                .context("could not save the key in the Keychain")
        }

        pub fn read(&self) -> Result<String> {
            let key = get_generic_password(SERVICE, &self.account)?;
            Ok(String::from_utf8(key)?)
        }

        pub fn remove(&self) -> Result<()> {
            match delete_generic_password(SERVICE, &self.account) {
                Err(error) if error.code() != NOT_FOUND => Err(error.into()),
                _ => Ok(()),
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod vault {
    use std::io::ErrorKind;
    use std::path::PathBuf;

    use anyhow::Result;

    use crate::identity::write_private;
    use crate::paths::DataDir;

    #[derive(Debug, Clone)]
    pub struct Vault(PathBuf);

    impl Vault {
        pub fn new(dir: &DataDir) -> Self {
            Self(dir.linear_key())
        }

        pub fn save(&self, key: &str) -> Result<()> {
            write_private(&self.0, key)
        }

        pub fn read(&self) -> Result<String> {
            Ok(std::fs::read_to_string(&self.0)?)
        }

        pub fn remove(&self) -> Result<()> {
            match std::fs::remove_file(&self.0) {
                Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
                _ => Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_kept_apart_from_the_account_and_never_printed() {
        let folder = tempfile::tempdir().unwrap();
        let dir = DataDir::open(folder.path().join("data")).unwrap();
        let keys = Keys::new(&dir);
        assert_eq!(keys.account().unwrap(), None);
        assert!(keys.key().is_err());
        keys.remove().unwrap();

        let account = Account {
            workspace: "Acme".into(),
            user: "Kim".into(),
            connected_at: 1,
        };
        for text in ["first-secret", " second-secret\n"] {
            let key = Key::new(text).unwrap();
            keys.save(&key, &account).unwrap();
            assert_eq!(keys.key().unwrap(), key);
            assert_eq!(keys.account().unwrap().as_ref(), Some(&account));
            assert!(!format!("{key:?} {keys:?}").contains("secret"));
        }
        let shown = std::fs::read_to_string(dir.linear_account()).unwrap();
        assert!(!shown.contains("secret"));

        keys.remove().unwrap();
        assert_eq!(keys.account().unwrap(), None);
        assert!(keys.key().is_err());
        assert_eq!(Key::new(" \n"), None);
        assert_eq!(Key::new("two words"), None);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn only_the_user_can_read_the_file() {
        use std::os::unix::fs::PermissionsExt;

        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("key");
        write_private(&path, "old").unwrap();
        write_private(&path, "new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
