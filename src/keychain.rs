//! GnuPG passphrases kept in the macOS login Keychain for Touch ID.
//!
//! `passgui-pinentry` saves the passphrase gpg-agent asked it for under the key's keygrip, and
//! answers later requests from here once Touch ID (or the Mac's login password) confirms the
//! user. passGUI itself only checks which keygrips have an item and deletes them when the user
//! asks for the passphrase to be required again (`unlock::require_passphrase`).

use core_foundation::data::CFData;
use security_framework::item::{ItemAddOptions, ItemAddValue, ItemClass, ItemSearchOptions, Limit};
use security_framework::passwords::{delete_generic_password, get_generic_password};
use zeroize::Zeroizing;

/// `errSecItemNotFound`.
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;
/// `errSecDuplicateItem`.
const ERR_SEC_DUPLICATE_ITEM: i32 = -25299;

/// Keychain service name of every item; the account is the keygrip.
pub const SERVICE: &str = "passGUI GnuPG passphrase";

/// The keygrip in a pinentry `SETKEYINFO` value (`n/<grip>` for a normal key, `s/<grip>` for a
/// gpg-agent session key), or `None` for `--`, which asks that nothing be cached.
pub fn keygrip_of_keyinfo(keyinfo: &str) -> Option<&str> {
    let grip = keyinfo
        .strip_prefix("n/")
        .or_else(|| keyinfo.strip_prefix("s/"))
        .unwrap_or(keyinfo);
    let valid = !grip.is_empty() && grip.bytes().all(|b| b.is_ascii_hexdigit());
    valid.then_some(grip)
}

/// Whether an item exists for `keygrip`. Reads attributes only, never the secret, so it neither
/// needs Touch ID nor triggers a Keychain access prompt.
pub fn contains(keygrip: &str) -> bool {
    ItemSearchOptions::new()
        .class(ItemClass::generic_password())
        .service(SERVICE)
        .account(keygrip)
        .load_attributes(true)
        .limit(Limit::Max(1))
        .search()
        .is_ok_and(|found| !found.is_empty())
}

/// Whether any of `keygrips` has an item.
pub fn holds_any(keygrips: &[String]) -> bool {
    keygrips.iter().any(|g| contains(g))
}

/// The passphrase saved for `keygrip`. Callers confirm the user first (Touch ID).
pub fn get(keygrip: &str) -> Option<Zeroizing<String>> {
    let bytes = Zeroizing::new(get_generic_password(SERVICE, keygrip).ok()?);
    String::from_utf8(bytes.to_vec()).ok().map(Zeroizing::new)
}

/// Saves the passphrase for `keygrip` in a new item.
///
/// Never updates an item in place: an item another program planted under this name keeps its
/// own access list on update, which could let that program read the passphrase saved into it.
/// So the old item is deleted and the new one goes in with `SecItemAdd` alone; a duplicate
/// (an item that reappeared in between) fails the save instead of being updated. A new item's
/// access list trusts only the binary that created it.
pub fn set(keygrip: &str, passphrase: &str) -> Result<(), String> {
    delete(keygrip)?;
    let mut item = ItemAddOptions::new(ItemAddValue::Data {
        class: ItemClass::generic_password(),
        data: CFData::from_buffer(passphrase.as_bytes()),
    });
    item.set_service(SERVICE)
        .set_account_name(keygrip)
        .set_label(SERVICE);
    item.add().map_err(|e| {
        if e.code() == ERR_SEC_DUPLICATE_ITEM {
            "a Keychain item for this key appeared while saving; not saved".to_owned()
        } else {
            e.to_string()
        }
    })
}

/// Deletes the item for `keygrip`; a missing item is not an error.
pub fn delete(keygrip: &str) -> Result<(), String> {
    match delete_generic_password(SERVICE, keygrip) {
        Ok(()) => Ok(()),
        Err(e) if e.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keygrip_of_keyinfo_accepts_agent_forms_only() {
        let grip = "0123456789ABCDEF0123456789ABCDEF01234567";
        assert_eq!(keygrip_of_keyinfo(&format!("n/{grip}")), Some(grip));
        assert_eq!(keygrip_of_keyinfo(&format!("s/{grip}")), Some(grip));
        assert_eq!(keygrip_of_keyinfo(grip), Some(grip));
        assert_eq!(keygrip_of_keyinfo("--"), None);
        assert_eq!(keygrip_of_keyinfo(""), None);
        assert_eq!(keygrip_of_keyinfo("n/../../etc"), None);
    }
}
