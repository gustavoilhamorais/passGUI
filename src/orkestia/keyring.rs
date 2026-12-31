//! Where the Orkestia Vault API key is kept: the desktop keyring (the Secret Service on Linux:
//! GNOME Keyring, KWallet, KeePassXC), or the login Keychain on macOS. Never `config.json`.
//!
//! Tests and the demo use [`KeyStore::memory`], which never touches the desktop keyring.

use super::client::ApiKey;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

/// The keyring item's label (Linux) and service name (macOS).
pub const LABEL: &str = "passGUI: Orkestia Vault API key";

#[derive(Clone)]
pub enum KeyStore {
    /// The desktop keyring.
    System,
    /// A map in memory, for tests and the demo.
    Memory(Arc<Mutex<HashMap<String, ApiKey>>>),
}

impl fmt::Debug for KeyStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::System => "KeyStore::System",
            Self::Memory(_) => "KeyStore::Memory",
        })
    }
}

impl KeyStore {
    pub fn memory() -> Self {
        Self::Memory(Arc::default())
    }

    /// Saves `key` for `account`, replacing what was there.
    pub fn save(&self, account: &str, key: &ApiKey) -> Result<(), String> {
        match self {
            Self::System => system::save(account, key),
            Self::Memory(map) => {
                lock(map).insert(account.to_owned(), key.clone());
                Ok(())
            }
        }
    }

    /// The key saved for `account`, if any.
    pub fn load(&self, account: &str) -> Result<Option<ApiKey>, String> {
        match self {
            Self::System => system::load(account),
            Self::Memory(map) => Ok(lock(map).get(account).cloned()),
        }
    }

    /// Forgets the key for `account`; a missing one is not an error.
    pub fn delete(&self, account: &str) -> Result<(), String> {
        match self {
            Self::System => system::delete(account),
            Self::Memory(map) => {
                lock(map).remove(account);
                Ok(())
            }
        }
    }

    /// How many keys the in-memory store holds (`None` for the desktop keyring), for tests.
    pub fn len(&self) -> Option<usize> {
        match self {
            Self::System => None,
            Self::Memory(map) => Some(lock(map).len()),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == Some(0)
    }
}

fn lock(
    map: &Mutex<HashMap<String, ApiKey>>,
) -> std::sync::MutexGuard<'_, HashMap<String, ApiKey>> {
    map.lock().unwrap_or_else(|e| e.into_inner())
}

/// The login Keychain. Like [`crate::keychain`], a key is saved as a new item (the old one is
/// deleted first), so an item another program planted under this name can't keep its own access
/// list; the new item trusts only the passGUI that saved it.
#[cfg(target_os = "macos")]
mod system {
    use super::{ApiKey, LABEL};
    use core_foundation::data::CFData;
    use security_framework::item::{ItemAddOptions, ItemAddValue, ItemClass};
    use security_framework::passwords::{delete_generic_password, get_generic_password};
    use zeroize::Zeroizing;

    /// `errSecItemNotFound`.
    const NOT_FOUND: i32 = -25300;
    /// `errSecDuplicateItem`.
    const DUPLICATE: i32 = -25299;

    pub fn save(account: &str, key: &ApiKey) -> Result<(), String> {
        delete(account)?;
        let mut item = ItemAddOptions::new(ItemAddValue::Data {
            class: ItemClass::generic_password(),
            data: CFData::from_buffer(key.as_str().as_bytes()),
        });
        item.set_service(LABEL)
            .set_account_name(account)
            .set_label(LABEL);
        item.add().map_err(|e| {
            if e.code() == DUPLICATE {
                "A Keychain item for this vault appeared while saving; not saved.".to_owned()
            } else {
                format!(
                    "Couldn't save the API key in the Keychain (error {}).",
                    e.code()
                )
            }
        })
    }

    pub fn load(account: &str) -> Result<Option<ApiKey>, String> {
        match get_generic_password(LABEL, account) {
            Ok(bytes) => {
                let bytes = Zeroizing::new(bytes);
                let text = std::str::from_utf8(&bytes)
                    .map_err(|_| "The saved API key isn't text.".to_owned())?;
                Ok(Some(ApiKey::new(text)))
            }
            Err(e) if e.code() == NOT_FOUND => Ok(None),
            Err(e) => Err(format!(
                "Couldn't read the API key from the Keychain (error {}).",
                e.code()
            )),
        }
    }

    pub fn delete(account: &str) -> Result<(), String> {
        match delete_generic_password(LABEL, account) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == NOT_FOUND => Ok(()),
            Err(e) => Err(format!(
                "Couldn't delete the API key from the Keychain (error {}).",
                e.code()
            )),
        }
    }
}

/// The Secret Service D-Bus API. The key crosses the session bus in a "plain" session, as with
/// `secret-tool`: the bus is local to the user's login. passGUI doesn't drive keyring prompts,
/// so a locked keyring is reported, not unlocked.
#[cfg(not(target_os = "macos"))]
mod system {
    use super::{ApiKey, LABEL};
    use std::collections::HashMap;
    use std::time::Duration;
    use zbus::blocking::Connection;
    use zbus::blocking::connection::Builder;
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
    use zeroize::Zeroizing;

    const SERVICE: &str = "org.freedesktop.secrets";
    const PATH: &str = "/org/freedesktop/secrets";
    const SERVICE_IFACE: &str = "org.freedesktop.Secret.Service";
    /// The `xdg:schema` attribute of passGUI's items.
    const SCHEMA: &str = "io.github.passgui.OrkestiaVault";
    const NO_KEYRING: &str = "No desktop keyring (Secret Service) is running to keep the API key.";
    const LOCKED: &str = "Your desktop keyring is locked: unlock it, then try again.";

    fn connect() -> Result<Connection, String> {
        Builder::session()
            .and_then(|b| b.method_timeout(Duration::from_secs(10)).build())
            .map_err(|_| NO_KEYRING.to_owned())
    }

    fn failed(what: &str) -> impl Fn(zbus::Error) -> String + '_ {
        move |_| format!("The desktop keyring couldn't {what} the API key.")
    }

    fn attributes(account: &str) -> HashMap<&str, &str> {
        HashMap::from([("xdg:schema", SCHEMA), ("account", account)])
    }

    /// passGUI's items for `account`: (unlocked, locked).
    fn search(
        conn: &Connection,
        account: &str,
    ) -> zbus::Result<(Vec<OwnedObjectPath>, Vec<OwnedObjectPath>)> {
        let reply = conn.call_method(
            Some(SERVICE),
            PATH,
            Some(SERVICE_IFACE),
            "SearchItems",
            &(attributes(account),),
        )?;
        reply.body().deserialize()
    }

    fn open_session(conn: &Connection) -> zbus::Result<OwnedObjectPath> {
        let reply = conn.call_method(
            Some(SERVICE),
            PATH,
            Some(SERVICE_IFACE),
            "OpenSession",
            &("plain", Value::from("")),
        )?;
        let (_, session): (OwnedValue, OwnedObjectPath) = reply.body().deserialize()?;
        Ok(session)
    }

    fn close_session(conn: &Connection, session: &OwnedObjectPath) {
        let _ = conn.call_method(
            Some(SERVICE),
            session.as_str(),
            Some("org.freedesktop.Secret.Session"),
            "Close",
            &(),
        );
    }

    pub fn save(account: &str, key: &ApiKey) -> Result<(), String> {
        let conn = connect()?;
        let reply = conn
            .call_method(
                Some(SERVICE),
                PATH,
                Some(SERVICE_IFACE),
                "ReadAlias",
                &("default",),
            )
            .map_err(failed("save"))?;
        let collection: OwnedObjectPath = reply.body().deserialize().map_err(failed("save"))?;
        if collection.as_str() == "/" {
            return Err(
                "Your desktop keyring has no default collection to save the key in.".into(),
            );
        }
        let session = open_session(&conn).map_err(failed("save"))?;
        let properties: HashMap<&str, Value> = HashMap::from([
            ("org.freedesktop.Secret.Item.Label", Value::from(LABEL)),
            (
                "org.freedesktop.Secret.Item.Attributes",
                Value::from(attributes(account)),
            ),
        ]);
        let secret = (
            session.clone(),
            &[][..] as &[u8],
            key.as_str().as_bytes(),
            "text/plain",
        );
        let created = conn.call_method(
            Some(SERVICE),
            collection.as_str(),
            Some("org.freedesktop.Secret.Collection"),
            "CreateItem",
            &(properties, secret, true),
        );
        close_session(&conn, &session);
        let reply = created.map_err(failed("save"))?;
        let (_, prompt): (OwnedObjectPath, OwnedObjectPath) =
            reply.body().deserialize().map_err(failed("save"))?;
        // "/" means saved; anything else is an unlock prompt passGUI doesn't drive.
        if prompt.as_str() != "/" {
            return Err(LOCKED.to_owned());
        }
        Ok(())
    }

    pub fn load(account: &str) -> Result<Option<ApiKey>, String> {
        let conn = connect()?;
        let (unlocked, locked) = search(&conn, account).map_err(failed("read"))?;
        let Some(item) = unlocked.first() else {
            return if locked.is_empty() {
                Ok(None)
            } else {
                Err(LOCKED.to_owned())
            };
        };
        let session = open_session(&conn).map_err(failed("read"))?;
        let reply = conn.call_method(
            Some(SERVICE),
            item.as_str(),
            Some("org.freedesktop.Secret.Item"),
            "GetSecret",
            &(session.clone(),),
        );
        close_session(&conn, &session);
        let reply = reply.map_err(failed("read"))?;
        let (_, _, value, _): (OwnedObjectPath, Vec<u8>, Vec<u8>, String) =
            reply.body().deserialize().map_err(failed("read"))?;
        let value = Zeroizing::new(value);
        let text =
            std::str::from_utf8(&value).map_err(|_| "The saved API key isn't text.".to_owned())?;
        Ok(Some(ApiKey::new(text)))
    }

    pub fn delete(account: &str) -> Result<(), String> {
        let Ok(conn) = connect() else {
            return Ok(());
        };
        let (unlocked, locked) = search(&conn, account).map_err(failed("delete"))?;
        for item in unlocked.into_iter().chain(locked) {
            let reply = conn
                .call_method(
                    Some(SERVICE),
                    item.as_str(),
                    Some("org.freedesktop.Secret.Item"),
                    "Delete",
                    &(),
                )
                .map_err(failed("delete"))?;
            let prompt: OwnedObjectPath = reply.body().deserialize().map_err(failed("delete"))?;
            if prompt.as_str() != "/" {
                return Err(LOCKED.to_owned());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_saves_loads_and_forgets() {
        let keys = KeyStore::memory();
        let account = "https://mcp.orkestia.dev/mcp#0f1e";
        assert_eq!(
            keys.load(account).unwrap().map(|k| k.as_str().to_owned()),
            None
        );
        keys.save(account, &ApiKey::new("ork-test-key")).unwrap();
        assert_eq!(
            keys.load(account).unwrap().map(|k| k.as_str().to_owned()),
            Some("ork-test-key".to_owned())
        );
        assert_eq!(keys.len(), Some(1));
        keys.delete(account).unwrap();
        keys.delete(account).unwrap();
        assert!(keys.is_empty());
        assert_eq!(format!("{keys:?}"), "KeyStore::Memory");
    }
}
