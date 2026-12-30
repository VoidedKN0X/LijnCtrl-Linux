// SPDX-License-Identifier: GPL-3.0-only
//! The De Lijn API key and the optional GTFS Realtime key (ApiKeyStore.kt). Always stored encrypted:
//! with the credentials key in the keyring and, while the app lock is on, with the app PIN as well
//! (sealed in lock.rs). The readable keys only live in memory while the app is unlocked, and are
//! dropped the moment it locks.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::data::keysfile::ApiKeys;
use crate::data::{keys, lock, prefs};

const KS_PREFIX: &str = "ks1:";
pub const NOT_SAVED: &str = "This couldn't be saved. Is this phone's storage full?";

#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(default)]
struct Stored {
    api_key: Option<String>,
    gtfs_key: Option<String>,
}

/// Held while the file is read, changed and written, never while the keyring is asked.
static WRITING: Mutex<()> = Mutex::new(());
static API: Mutex<Option<String>> = Mutex::new(None);
static GTFS: Mutex<Option<String>> = Mutex::new(None);
/// A copy of the API key kept in memory while bus alerts or trip guidance run, so they can check live
/// times after the app locks (BusAlerts.keyCopy). Never written anywhere.
static ALERT_COPY: Mutex<Option<String>> = Mutex::new(None);
static GTFS_COPY: Mutex<Option<String>> = Mutex::new(None);

#[derive(Clone, Copy, PartialEq)]
pub enum Which {
    Api,
    Gtfs,
}

fn path() -> std::path::PathBuf {
    prefs::dir().join("keys.json")
}

fn load() -> Stored {
    crate::intact::load(&path())
}

/// False: it isn't on the disk.
#[must_use]
fn store(s: &Stored) -> bool {
    serde_json::to_vec_pretty(s).is_ok_and(|j| prefs::write_private(&path(), &j))
}

fn slot(w: Which) -> &'static Mutex<Option<String>> {
    match w {
        Which::Api => &API,
        Which::Gtfs => &GTFS,
    }
}

fn stored(s: &Stored, w: Which) -> Option<String> {
    match w {
        Which::Api => s.api_key.clone(),
        Which::Gtfs => s.gtfs_key.clone(),
    }
}

fn set_stored(s: &mut Stored, w: Which, v: Option<String>) {
    match w {
        Which::Api => s.api_key = v,
        Which::Gtfs => s.gtfs_key = v,
    }
}

/// (With [WRITING] held.)
#[must_use]
fn write(w: Which, v: Option<String>) -> bool {
    let mut s = load();
    set_stored(&mut s, w, v);
    store(&s)
}

/// Err: the keyring didn't answer. Ok(None): it can't be opened (any more).
fn decode(v: &str) -> Result<Option<String>, ()> {
    if lock::is_sealed(v) {
        return Ok(lock::open(v));
    }
    Ok(keys::decrypt_secret(v.strip_prefix(KS_PREFIX).unwrap_or(v))?.filter(|p| !p.is_empty()))
}

/// Reads the saved keys at start (the sealed ones wait for the first unlock). False: the keyring
/// didn't answer, so a saved one isn't known yet.
pub fn init() -> bool {
    let s = load();
    let mut all = true;
    for w in [Which::Api, Which::Gtfs] {
        if let Some(v) = stored(&s, w).filter(|v| !lock::is_sealed(v)) {
            if slot(w).lock().unwrap().is_some() {
                continue;
            }
            match decode(&v) {
                Ok(p) => *slot(w).lock().unwrap() = p,
                Err(()) => all = false,
            }
        }
    }
    all
}

/// A key is saved (it may be unreadable right now, while the app is locked).
pub fn has(w: Which) -> bool {
    stored(&load(), w).is_some()
}

/// The readable key, or None when there's none or the app is locked.
pub fn get(w: Which) -> Option<String> {
    slot(w).lock().unwrap().clone().filter(|k| !k.is_empty())
}

/// The De Lijn key for requests: the readable one, or the copy alerts keep while the app is locked.
pub fn current() -> Option<String> {
    get(Which::Api).or_else(|| ALERT_COPY.lock().unwrap().clone())
}

pub fn gtfs_current() -> Option<String> {
    get(Which::Gtfs).or_else(|| GTFS_COPY.lock().unwrap().clone())
}

/// `key` the way it's written: with the PIN's key, or with the keyring's only (that asks the keyring).
/// None: it should be sealed, and the app is locked.
fn wrap(key: &str, seal: bool) -> anyhow::Result<Option<String>> {
    if seal {
        return Ok(lock::seal(key));
    }
    Ok(Some(format!("{KS_PREFIX}{}", keys::encrypt_secret(key)?)))
}

/// Writes these keys in one go. `locked_too`: while the app is locked they are kept with the keyring's key until the next
/// unlock; otherwise Ok(false) and nothing is written.
fn put(new: &[(Which, String)], locked_too: bool) -> anyhow::Result<bool> {
    loop {
        let on = lock::seal_now();
        let seal = on && (lock::is_open() || !locked_too);
        let mut ready = vec![];
        for (w, key) in new {
            match wrap(key, seal)? {
                Some(v) => ready.push((*w, v)),
                None if locked_too => break,
                None => return Ok(false),
            }
        }
        let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        // The keyring was waited for: the lock can have gone on or off meanwhile.
        if ready.len() < new.len() || on != lock::seal_now() || (on && locked_too && seal != lock::is_open()) {
            continue;
        }
        let mut s = load();
        for (w, v) in ready {
            set_stored(&mut s, w, Some(v));
        }
        if !store(&s) {
            anyhow::bail!("{}", crate::i18n::t(NOT_SAVED));
        }
        for (w, key) in new {
            *slot(*w).lock().unwrap() = Some(key.clone());
        }
        // Locked while this was being saved: the readable keys don't stay in memory.
        if lock::enabled_and_locked() {
            on_locked();
        }
        return Ok(true);
    }
}

/// Saves a new key: sealed with the PIN when the app lock is on, otherwise with the keyring only.
pub fn set(w: Which, key: &str) -> anyhow::Result<()> {
    put(&[(w, key.trim().to_string())], true).map(|_| ())
}

/// The saved keys for a file (keysfile.rs). None when there are none, or when one of them can't be
/// opened right now: a file with only a part of them would look complete.
pub fn to_export() -> Option<ApiKeys> {
    if [Which::Api, Which::Gtfs].iter().any(|w| has(*w) && get(*w).is_none()) {
        return None;
    }
    let keys = ApiKeys { api_key: get(Which::Api), gtfs_key: get(Which::Gtfs) };
    (!keys.is_empty()).then_some(keys)
}

/// Saves the keys from a file in one write; one that isn't in it stays as it is. False: nothing
/// changed. Asks the keyring, so off the main thread.
pub fn set_all(keys: ApiKeys) -> bool {
    let new: Vec<_> = [(Which::Api, keys.api_key), (Which::Gtfs, keys.gtfs_key)].into_iter().filter_map(|(w, k)| Some((w, k?))).collect();
    // (With the lock on, only sealed with the PIN: not when the app was locked meanwhile.)
    !new.is_empty() && put(&new, false).unwrap_or(false)
}

/// False: it couldn't be deleted from the disk, so it is still there (it would be back at the next start).
#[must_use]
pub fn clear(w: Which) -> bool {
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    if !write(w, None) {
        return false;
    }
    *slot(w).lock().unwrap() = None;
    if w == Which::Api {
        forget_copies();
    }
    true
}

/// Alerts or guidance are set: keep a copy of the keys in memory (never on storage).
pub fn keep_copies() {
    if let Some(k) = get(Which::Api) {
        *ALERT_COPY.lock().unwrap() = Some(k);
    }
    if let Some(k) = get(Which::Gtfs) {
        *GTFS_COPY.lock().unwrap() = Some(k);
    }
}

/// No alerts or guidance any more, or the key was removed or replaced: drop the copies.
pub fn forget_copies() {
    *ALERT_COPY.lock().unwrap() = None;
    *GTFS_COPY.lock().unwrap() = None;
}

/// The app lock was just turned on: seal the keys with the PIN from now on.
pub fn seal_all() {
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    for w in [Which::Api, Which::Gtfs] {
        if let Some(plain) = get(w).filter(|_| lock::seal_now()) {
            if let Some(s) = lock::seal(&plain) {
                // (Not written: sealed at the next unlock.)
                let _ = write(w, Some(s));
            }
        }
    }
}

/// Turns the app lock off when it is still open and was locked `at` times by now: the keys go back to keyring-only encryption
/// first, and nothing is sealed any more from here on, as the key for that goes. False: the lock is still on, and so are the
/// seals. (Off the main thread: a keyring that doesn't answer is waited for.)
pub fn turn_off_lock(at: u32) -> bool {
    let leaving = lock::Leaving::new();
    let off = unseal_all().is_ok() && lock::disable_since(at);
    drop(leaving);
    if !off {
        // Still on: sealed with the PIN again, as before (or at the next unlock).
        seal_all();
        if !lock::is_open() {
            on_locked();
        }
    }
    off
}

/// What is under the seal `v`. Ok(None): damaged for good, as it doesn't open though the vault is open. Err: the vault is
/// shut, so nobody knows.
fn unsealed(v: &str, open: impl Fn(&str) -> Option<String>, vault_open: impl Fn() -> bool) -> Result<Option<String>, ()> {
    if let Some(p) = open(v) {
        return Ok(Some(p));
    }
    if !vault_open() {
        return Err(());
    }
    Ok(open(v)) // (Shut a moment ago and open again by now.)
}

/// Back to keyring-only encryption (the vault is still open). Err: something is still sealed, so the lock has to stay. Only
/// a damaged seal, which the lock's own key doesn't open, stays as it is.
fn unseal_all() -> anyhow::Result<()> {
    for w in [Which::Api, Which::Gtfs] {
        loop {
            let was = stored(&load(), w);
            let plain = match (get(w), &was) {
                (_, None) => None,
                (Some(p), _) => Some(p),
                (None, Some(v)) if lock::is_sealed(v) => unsealed(v, lock::open, lock::is_open).map_err(|_| anyhow::anyhow!("still sealed"))?,
                (None, Some(v)) => decode(v).map_err(|_| anyhow::anyhow!("{}", crate::i18n::t("Couldn't open the keyring to keep your API key safe.")))?,
            };
            let Some(p) = plain else { break };
            let v = wrap(&p, false)?;
            let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
            // (Another key saved while the keyring was asked: that one, then.)
            if stored(&load(), w) != was {
                continue;
            }
            if !write(w, v) {
                anyhow::bail!("{}", crate::i18n::t(NOT_SAVED));
            }
            *slot(w).lock().unwrap() = Some(p);
            break;
        }
    }
    Ok(())
}

/// Locked: the readable keys leave memory.
pub fn on_locked() {
    if lock::enabled() {
        *API.lock().unwrap() = None;
        *GTFS.lock().unwrap() = None;
    }
}

/// Unlocked: read the keys again, and seal any that somehow aren't sealed yet.
pub fn on_unlocked() {
    let s = load();
    for w in [Which::Api, Which::Gtfs] {
        let Some(v) = stored(&s, w) else { continue };
        let Ok(plain) = decode(&v) else {
            crate::data::start::again();
            continue;
        };
        let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        if stored(&load(), w).as_ref() != Some(&v) {
            continue; // Another key was saved meanwhile, or this one was removed.
        }
        if !lock::is_sealed(&v) && lock::seal_now() {
            if let Some(p) = &plain {
                if let Some(sealed) = lock::seal(p) {
                    // (Not written: again at the next unlock.)
                    let _ = write(w, Some(sealed));
                }
            }
        }
        *slot(w).lock().unwrap() = plain;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Turning the lock off may leave a damaged seal behind, never one that only can't be opened right now.
    #[test]
    fn only_a_damaged_seal_lets_the_lock_go() {
        let key = [7u8; 32];
        let good = keys::b64(&keys::seal(&key, b"a key"));
        let open = |v: &str| keys::open(&key, &keys::unb64(v)?).and_then(|b| String::from_utf8(b).ok());
        assert_eq!(unsealed(&good, open, || true), Ok(Some("a key".into())));
        let damaged = keys::b64(&keys::seal(&[8u8; 32], b"a key"));
        assert_eq!(unsealed(&damaged, open, || true), Ok(None));
        // Locked in between: it stays on, whether the seal is good or not.
        assert_eq!(unsealed(&good, |_| None, || false), Err(()));
        assert_eq!(unsealed(&damaged, |_| None, || false), Err(()));
        // Locked and unlocked again between the two looks.
        let first = std::cell::Cell::new(true);
        assert_eq!(unsealed(&good, |v| if first.replace(false) { None } else { open(v) }, || true), Ok(Some("a key".into())));
    }
}

/// Test hook: CTRL_TEST_GAP=30 goes on saving the GTFS key for that many seconds from the PIN on that turns the lock off, and says
/// each time whether it is sealed.
#[cfg(feature = "testhooks")]
pub fn test_gap() {
    let Some(n) = std::env::var("CTRL_TEST_GAP").ok().and_then(|v| v.parse::<u32>().ok()) else { return };
    std::thread::spawn(move || {
        for i in 0..n * 2 {
            let saved = set(Which::Gtfs, &format!("kept in the gap {i}")).is_ok();
            println!("TEST gap {i}: lock on {}, open {}, saved {saved}, key sealed {:?}", lock::enabled(), lock::is_open(), stored(&load(), Which::Gtfs).map(|v| lock::is_sealed(&v)));
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    });
}
