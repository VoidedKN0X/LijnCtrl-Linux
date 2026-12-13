// SPDX-License-Identifier: GPL-3.0-only
//! Files encrypted at rest (SealedFile.kt): AES-256-GCM with the data key kept in the keyring (never
//! in the app's files), so a copy of LijnCtrl's files doesn't show your saved stops and routes. The
//! data key has nothing to do with the app lock, so background checks can read the files too.

use std::path::Path;

use crate::data::keys;

const MAGIC: &[u8] = b"LCSEAL1\n";

pub fn is_sealed(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

/// Encrypts `plain` with the data key (made the first time with `create`). None without a keyring.
pub fn seal(plain: &[u8], create: bool) -> Option<Vec<u8>> {
    let key = keys::get(keys::DATA, create)?;
    let mut out = MAGIC.to_vec();
    out.extend(keys::seal(&key, plain));
    // Only kept when it opens again.
    if open(&out).as_deref() != Some(plain) {
        return None;
    }
    Some(out)
}

/// Decrypts a sealed file; None when the key is missing or doesn't fit.
pub fn open(bytes: &[u8]) -> Option<Vec<u8>> {
    let data = bytes.strip_prefix(MAGIC)?;
    let key = keys::get(keys::DATA, false)?;
    keys::open(&key, data)
}

/// Reads a file that may be sealed: Ok(Some(plain)), Ok(None) when there's no file, Err when it can't be opened.
pub fn read(path: &Path) -> Result<Option<Vec<u8>>, ()> {
    let Ok(bytes) = std::fs::read(path) else { return Ok(None) };
    if !is_sealed(&bytes) {
        return Ok(Some(bytes));
    }
    open(&bytes).map(Some).ok_or(())
}

/// Writes `plain` sealed when there's a data key (or one can be made), as plain JSON otherwise (as
/// Android does on a phone without one).
pub fn write(path: &Path, plain: &[u8]) -> bool {
    match seal(plain, true) {
        Some(s) => crate::data::prefs::write_private(path, &s),
        None => crate::data::prefs::write_private(path, plain),
    }
}

/// Only ever written sealed (caches): without a data key nothing is written.
pub fn write_sealed_only(path: &Path, plain: &[u8]) -> bool {
    match seal(plain, false) {
        Some(s) => crate::data::prefs::write_private(path, &s),
        None => false,
    }
}
