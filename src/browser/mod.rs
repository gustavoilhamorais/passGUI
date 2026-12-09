//! The browser extension's link to passGUI: autofill and passkeys (WebAuthn) for pages, over
//! Native Messaging. The extension talks to `passgui-native-host`, which relays each message to
//! the running passGUI over a Unix socket ([`ipc`]). passGUI checks every request, asks the
//! user before any passkey is used or made, and keeps all keys and decryption to itself.

pub mod flatpak;
pub mod hosts;
pub mod ipc;
pub mod protocol;
pub mod requests;
pub mod work;
