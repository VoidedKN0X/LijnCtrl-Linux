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

#[must_use]
fn write(w: Which, v: Option<String>) -> bool {
    let mut s = load();
    match w {
        Which::Api => s.api_key = v,
        Which::Gtfs => s.gtfs_key = v,
    }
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

/// Saves a new key: sealed with the PIN when the app lock is on, otherwise with the keyring only.
pub fn set(w: Which, key: &str) -> anyhow::Result<()> {
    let k = key.trim().to_string();
    let sealed = if lock::enabled() { lock::seal(&k) } else { None };
    let v = match sealed {
        Some(s) => s,
        None => format!("{KS_PREFIX}{}", keys::encrypt_secret(&k)?),
    };
    if !write(w, Some(v)) {
        anyhow::bail!("{}", crate::i18n::t(NOT_SAVED));
    }
    *slot(w).lock().unwrap() = Some(k);
    Ok(())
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
    let new = [(Which::Api, keys.api_key), (Which::Gtfs, keys.gtfs_key)];
    let mut ready = vec![];
    for (w, key) in new.into_iter().filter_map(|(w, k)| Some((w, k?))) {
        // With the lock on, only sealed with the PIN: not when the app was locked meanwhile.
        let sealed = if lock::enabled() { lock::seal(&key) } else { keys::encrypt_secret(&key).ok().map(|s| format!("{KS_PREFIX}{s}")) };
        let Some(sealed) = sealed else { return false };
        ready.push((w, key, sealed));
    }
    let mut s = load();
    for (w, _, sealed) in &ready {
        match w {
            Which::Api => s.api_key = Some(sealed.clone()),
            Which::Gtfs => s.gtfs_key = Some(sealed.clone()),
        }
    }
    if ready.is_empty() || !serde_json::to_vec_pretty(&s).is_ok_and(|j| prefs::write_private(&path(), &j)) {
        return false;
    }
    for (w, key, _) in ready {
        *slot(w).lock().unwrap() = Some(key);
    }
    // Locked while this was being saved: the readable keys don't stay in memory.
    if lock::enabled_and_locked() {
        on_locked();
    }
    true
}

/// False: it couldn't be deleted from the disk, so it is still there (it would be back at the next start).
#[must_use]
pub fn clear(w: Which) -> bool {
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
    for w in [Which::Api, Which::Gtfs] {
        if let Some(plain) = get(w) {
            if let Some(s) = lock::seal(&plain) {
                // (Not written: sealed at the next unlock.)
                let _ = write(w, Some(s));
            }
        }
    }
}

/// The app lock is being turned off (the vault is still open): back to keyring-only encryption.
pub fn unseal_all() -> anyhow::Result<()> {
    let s = load();
    for w in [Which::Api, Which::Gtfs] {
        let plain = match (get(w), stored(&s, w)) {
            (Some(p), _) => Some(p),
            (None, Some(v)) => decode(&v).map_err(|_| anyhow::anyhow!("{}", crate::i18n::t("Couldn't open the keyring to keep your API key safe.")))?,
            (None, None) => None,
        };
        if let Some(p) = plain {
            let _ = write(w, Some(format!("{KS_PREFIX}{}", keys::encrypt_secret(&p)?)));
            *slot(w).lock().unwrap() = Some(p);
        }
    }
    // Looked at on disk: locked meanwhile, or not written (disk full), the lock's key is still needed.
    let s = load();
    anyhow::ensure!([Which::Api, Which::Gtfs].iter().all(|w| !lock::is_sealed(&stored(&s, *w).unwrap_or_default())), "still sealed");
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
        if !lock::is_sealed(&v) && lock::enabled() {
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
