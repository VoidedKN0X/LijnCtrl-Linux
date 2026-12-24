// SPDX-License-Identifier: GPL-3.0-only
//! The De Lijn API key and the optional GTFS Realtime key (ApiKeyStore.kt). Always stored encrypted:
//! with the credentials key in the keyring and, while the app lock is on, with the app PIN as well
//! (sealed in lock.rs). The readable keys only live in memory while the app is unlocked, and are
//! dropped the moment it locks.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::data::{keys, lock, prefs};

const KS_PREFIX: &str = "ks1:";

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
    std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn store(s: &Stored) {
    if let Ok(j) = serde_json::to_vec_pretty(s) {
        prefs::write_private(&path(), &j);
    }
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

fn write(w: Which, v: Option<String>) {
    let mut s = load();
    match w {
        Which::Api => s.api_key = v,
        Which::Gtfs => s.gtfs_key = v,
    }
    store(&s);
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
    write(w, Some(v));
    *slot(w).lock().unwrap() = Some(k);
    Ok(())
}

pub fn clear(w: Which) {
    write(w, None);
    *slot(w).lock().unwrap() = None;
    if w == Which::Api {
        forget_copies();
    }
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
                write(w, Some(s));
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
            write(w, Some(format!("{KS_PREFIX}{}", keys::encrypt_secret(&p)?)));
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
                    write(w, Some(sealed));
                }
            }
        }
        *slot(w).lock().unwrap() = plain;
    }
}
