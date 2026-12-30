//! Sign-ins on disk are encrypted. The key is kept in the system's password
//! store (the Mac's keychain, Windows' Credential Manager, the Linux keyring),
//! so a copy of Gamp's folder is no use to anyone.
//!
//! In memory a secret is as you typed it; `#[serde(with = "vault::secret")]`
//! seals it on the way to the file. Where there is no password store (a Linux
//! without a keyring) the file holds it as before, readable by you alone.
//! When the store can't be opened for now, a secret stays sealed, in memory
//! too, and goes back to the file as it was: nothing is lost by saving.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rand::RngCore;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};

/// What a sealed text begins with; nobody can type the first character.
const MARK: &str = "\u{1}gamp1:";
const SERVICE: &str = "co.fillinthe.gamp";
pub const LOCKED: &str = "Gamp can't open the saved sign-in: your computer's password store is locked or has changed. Unlock it and try again, or remove this source and add it again.";

type Key = [u8; 32];

/// The key once it's known, or when the store last didn't answer.
enum Known {
    Nothing,
    Key(Key),
    No(Instant),
}

static KNOWN: Mutex<Known> = Mutex::new(Known::Nothing);

/// The key. `make`: a new one if the store has none.
fn key(make: bool) -> Option<Key> {
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    match &*known {
        Known::Key(k) => return Some(*k),
        // Not asked again for every track of a list.
        Known::No(at) if at.elapsed() < Duration::from_secs(if cfg!(test) { 0 } else { 5 }) => return None,
        _ => {}
    }
    let found = ask(move || match store::get()? {
        Some(k) => Ok(Some(k)),
        None if make => {
            let mut k = Key::default();
            rand::thread_rng().fill_bytes(&mut k);
            store::set(&k)?;
            // Only a key that is really there may lock anything.
            if store::get()? == Some(k) { Ok(Some(k)) } else { Err("it didn't keep the key".into()) }
        }
        None => Ok(None),
    });
    *known = match &found {
        Ok(Some(k)) => Known::Key(*k),
        Ok(None) => Known::Nothing,
        Err(e) => {
            log::warn!("the system's password store: {e}");
            Known::No(Instant::now())
        }
    };
    found.ok().flatten()
}

/// On a thread of its own, and not for long: a store that hangs mustn't take Gamp along.
fn ask<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| Err("no answer".into()))
}

fn cipher(k: &Key) -> LessSafeKey {
    LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, k).expect("32 bytes"))
}

pub fn is_sealed(s: &str) -> bool {
    s.starts_with(MARK)
}

/// For the file: sealed if there's a password store, as it is if not.
pub fn seal(s: &str) -> String {
    if s.is_empty() || is_sealed(s) {
        return s.to_owned();
    }
    let Some(k) = key(true) else { return s.to_owned() };
    let mut nonce = [0u8; NONCE_LEN];
    rand::thread_rng().fill_bytes(&mut nonce);
    let mut data = s.as_bytes().to_vec();
    if cipher(&k).seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut data).is_err() {
        return s.to_owned();
    }
    format!("{MARK}{}", STANDARD.encode([&nonce[..], &data].concat()))
}

/// From the file. What can't be opened stays sealed (see `is_sealed`).
pub fn open(s: String) -> String {
    let Some(b64) = s.strip_prefix(MARK) else { return s };
    let plain = || {
        let mut data = STANDARD.decode(b64).ok()?;
        let nonce: [u8; NONCE_LEN] = data.get(..NONCE_LEN)?.try_into().ok()?;
        let k = key(false)?;
        let plain = cipher(&k).open_in_place(Nonce::assume_unique_for_key(nonce), Aad::empty(), data.get_mut(NONCE_LEN..)?).ok()?;
        String::from_utf8(plain.to_vec()).ok()
    };
    plain().unwrap_or(s)
}

/// Delete my data: the key goes too.
pub fn forget() {
    *KNOWN.lock().unwrap_or_else(|e| e.into_inner()) = Known::Nothing;
    if let Err(e) = ask(store::delete) {
        log::warn!("the system's password store: {e}");
    }
}

/// For `#[serde(with)]`: a secret, sealed in the file.
pub mod secret {
    pub fn serialize<S: serde::Serializer>(v: &str, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::seal(v))
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
        <String as serde::Deserialize>::deserialize(d).map(super::open)
    }
}

/// The same for an address: sealed when a password is in it (http://ann:secret@nas).
pub mod address {
    pub fn has_password(url: &str) -> bool {
        url::Url::parse(url).is_ok_and(|u| u.password().is_some())
    }
    pub fn serialize<S: serde::Serializer>(v: &str, s: S) -> Result<S::Ok, S::Error> {
        if has_password(v) { s.serialize_str(&super::seal(v)) } else { s.serialize_str(v) }
    }
    pub use super::secret::deserialize;
    /// And for several.
    pub mod list {
        pub fn serialize<S: serde::Serializer>(v: &[String], s: S) -> Result<S::Ok, S::Error> {
            s.collect_seq(v.iter().map(|u| if super::has_password(u) { crate::vault::seal(u) } else { u.clone() }))
        }
        pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
            <Vec<String> as serde::Deserialize>::deserialize(d).map(|v| v.into_iter().map(crate::vault::open).collect())
        }
    }
}

static IN_USE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Only the real program asks for this, at its start: tests, and runs with a
/// data folder of their own, leave the computer's password store alone.
pub fn use_password_store() {
    IN_USE.store(true, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(not(test))]
mod store {
    use super::{IN_USE, Key, SERVICE, system};

    /// (A test run of the program names an entry of its own.)
    fn entry() -> String {
        std::env::var("GAMP_PASSWORD_STORE").ok().filter(|e| !e.is_empty()).unwrap_or_else(|| "Gamp sign-ins".into())
    }

    fn left_alone() -> bool {
        !IN_USE.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn get() -> Result<Option<Key>, String> {
        if left_alone() {
            return Err("not in use".into());
        }
        match system::get(SERVICE, &entry())? {
            Some(b) => b.try_into().map(Some).map_err(|_| "the key there isn't Gamp's".into()),
            None => Ok(None),
        }
    }
    pub fn set(k: &Key) -> Result<(), String> {
        system::set(SERVICE, &entry(), k)
    }
    pub fn delete() -> Result<(), String> {
        if left_alone() { Ok(()) } else { system::delete(SERVICE, &entry()) }
    }
}

/// The Mac's keychain. It never puts up its password box: what it would ask
/// about counts as locked.
#[cfg(target_os = "macos")]
mod system {
    use security_framework::os::macos::keychain::SecKeychain;
    use security_framework::passwords;
    const NOT_FOUND: i32 = -25300;

    pub fn get(service: &str, entry: &str) -> Result<Option<Vec<u8>>, String> {
        let _quiet = SecKeychain::disable_user_interaction().map_err(|e| e.to_string())?;
        match passwords::get_generic_password(service, entry) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.code() == NOT_FOUND => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
    pub fn set(service: &str, entry: &str, secret: &[u8]) -> Result<(), String> {
        let _quiet = SecKeychain::disable_user_interaction().map_err(|e| e.to_string())?;
        passwords::set_generic_password(service, entry, secret).map_err(|e| e.to_string())
    }
    pub fn delete(service: &str, entry: &str) -> Result<(), String> {
        let _quiet = SecKeychain::disable_user_interaction().map_err(|e| e.to_string())?;
        match passwords::delete_generic_password(service, entry) {
            Err(e) if e.code() != NOT_FOUND => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

/// Windows' Credential Manager.
#[cfg(windows)]
mod system {
    use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
    use windows_sys::Win32::Security::Credentials::{CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }
    fn name(service: &str, entry: &str) -> Vec<u16> {
        wide(&format!("{service}/{entry}"))
    }
    fn failed() -> String {
        std::io::Error::last_os_error().to_string()
    }

    pub fn get(service: &str, entry: &str) -> Result<Option<Vec<u8>>, String> {
        let mut c: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: a zero-ended name, and what comes back is read before it's freed.
        unsafe {
            if CredReadW(name(service, entry).as_ptr(), CRED_TYPE_GENERIC, 0, &mut c) == 0 {
                return if GetLastError() == ERROR_NOT_FOUND { Ok(None) } else { Err(failed()) };
            }
            let (at, n) = ((*c).CredentialBlob, (*c).CredentialBlobSize as usize);
            let b = if at.is_null() { Vec::new() } else { std::slice::from_raw_parts(at, n).to_vec() };
            CredFree(c.cast());
            Ok(Some(b))
        }
    }
    pub fn set(service: &str, entry: &str, secret: &[u8]) -> Result<(), String> {
        let (mut target, mut user, mut blob) = (name(service, entry), wide(entry), secret.to_vec());
        // SAFETY: all zeros is an empty CREDENTIALW; the pointers live through the call.
        unsafe {
            let mut c: CREDENTIALW = std::mem::zeroed();
            c.Type = CRED_TYPE_GENERIC;
            c.TargetName = target.as_mut_ptr();
            c.UserName = user.as_mut_ptr();
            c.CredentialBlob = blob.as_mut_ptr();
            c.CredentialBlobSize = blob.len() as u32;
            c.Persist = CRED_PERSIST_LOCAL_MACHINE;
            if CredWriteW(&c, 0) == 0 { Err(failed()) } else { Ok(()) }
        }
    }
    pub fn delete(service: &str, entry: &str) -> Result<(), String> {
        // SAFETY: a zero-ended name.
        unsafe {
            if CredDeleteW(name(service, entry).as_ptr(), CRED_TYPE_GENERIC, 0) == 0 && GetLastError() != ERROR_NOT_FOUND {
                return Err(failed());
            }
        }
        Ok(())
    }
}

/// The Linux keyring (GNOME Keyring, KWallet, KeePassXC), over D-Bus. A locked
/// one isn't asked to unlock: that would put up a password box at every start.
#[cfg(target_os = "linux")]
mod system {
    use std::collections::HashMap;

    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

    const BUS: &str = "org.freedesktop.secrets";
    const ROOT: &str = "/org/freedesktop/secrets";
    type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

    fn said(e: impl std::fmt::Display) -> String {
        e.to_string()
    }
    fn at<'a>(c: &Connection, path: &'a str, interface: &'a str) -> Result<Proxy<'a>, String> {
        Proxy::new(c, BUS, path, interface).map_err(said)
    }
    fn service(c: &Connection) -> Result<Proxy<'static>, String> {
        at(c, ROOT, "org.freedesktop.Secret.Service")
    }
    fn session(s: &Proxy) -> Result<OwnedObjectPath, String> {
        let (_, path): (OwnedValue, OwnedObjectPath) = s.call("OpenSession", &("plain", Value::from(""))).map_err(said)?;
        Ok(path)
    }
    fn find(s: &Proxy, service: &str, entry: &str) -> Result<Option<OwnedObjectPath>, String> {
        let (open, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = s.call("SearchItems", &(HashMap::from([("service", service), ("entry", entry)]),)).map_err(said)?;
        match open.into_iter().next() {
            None if !locked.is_empty() => Err("locked".into()),
            found => Ok(found),
        }
    }
    /// The keyring new things go in, if it's there and open.
    fn keyring(c: &Connection, s: &Proxy) -> Result<OwnedObjectPath, String> {
        let path: OwnedObjectPath = s.call("ReadAlias", &("default",)).map_err(said)?;
        if path.as_str() == "/" {
            return Err("there is no keyring".into());
        }
        if at(c, path.as_str(), "org.freedesktop.Secret.Collection")?.get_property::<bool>("Locked").map_err(said)? {
            return Err("locked".into());
        }
        Ok(path)
    }

    pub fn get(svc: &str, entry: &str) -> Result<Option<Vec<u8>>, String> {
        let c = Connection::session().map_err(said)?;
        let s = service(&c)?;
        let Some(item) = find(&s, svc, entry)? else {
            // (A locked keyring may not say what it holds.)
            return keyring(&c, &s).map(|_| None);
        };
        let (_, _, value, _): Secret = at(&c, item.as_str(), "org.freedesktop.Secret.Item")?.call::<_, _, (Secret,)>("GetSecret", &(session(&s)?,)).map_err(said)?.0;
        Ok(Some(value))
    }
    pub fn set(svc: &str, entry: &str, secret: &[u8]) -> Result<(), String> {
        let c = Connection::session().map_err(said)?;
        let s = service(&c)?;
        let to = keyring(&c, &s)?;
        let props = HashMap::from([
            ("org.freedesktop.Secret.Item.Label", Value::from(entry)),
            ("org.freedesktop.Secret.Item.Attributes", Value::from(HashMap::from([("service", svc), ("entry", entry)]))),
        ]);
        let secret = (session(&s)?, Vec::<u8>::new(), secret.to_vec(), "application/octet-stream");
        let (item, _): (OwnedObjectPath, OwnedObjectPath) = at(&c, to.as_str(), "org.freedesktop.Secret.Collection")?.call("CreateItem", &(props, secret, true)).map_err(said)?;
        if item.as_str() == "/" { Err("it wants to ask first".into()) } else { Ok(()) }
    }
    pub fn delete(svc: &str, entry: &str) -> Result<(), String> {
        let c = Connection::session().map_err(said)?;
        if let Some(item) = find(&service(&c)?, svc, entry)? {
            let _: OwnedObjectPath = at(&c, item.as_str(), "org.freedesktop.Secret.Item")?.call("Delete", &()).map_err(said)?;
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
mod system {
    pub fn get(_: &str, _: &str) -> Result<Option<Vec<u8>>, String> {
        Err("none here".into())
    }
    pub fn set(_: &str, _: &str, _: &[u8]) -> Result<(), String> {
        Err("none here".into())
    }
    pub fn delete(_: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
}

/// The tests' own password store, never the computer's.
#[cfg(test)]
pub(crate) mod store {
    use super::*;

    /// One test at a time may lock it.
    pub static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    pub static HELD: Mutex<(bool, Option<Key>)> = Mutex::new((true, None));

    pub fn get() -> Result<Option<Key>, String> {
        let h = HELD.lock().unwrap();
        if h.0 { Ok(h.1) } else { Err("locked".into()) }
    }
    pub fn set(k: &Key) -> Result<(), String> {
        let mut h = HELD.lock().unwrap();
        if !h.0 {
            return Err("locked".into());
        }
        h.1 = Some(*k);
        Ok(())
    }
    pub fn delete() -> Result<(), String> {
        HELD.lock().unwrap().1 = None;
        Ok(())
    }
    /// As after a restart of Gamp, the store open or not.
    pub fn restart(open: bool) {
        *KNOWN.lock().unwrap() = Known::Nothing;
        HELD.lock().unwrap().0 = open;
    }
}
