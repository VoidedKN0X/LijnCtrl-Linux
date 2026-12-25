// SPDX-License-Identifier: GPL-3.0-only
//! Files encrypted at rest (SealedFile.kt): AES-256-GCM with the data key kept in the keyring (never
//! in the app's files), so a copy of LijnCtrl's files doesn't show your saved stops and routes. The
//! data key has nothing to do with the app lock, so background checks can read the files too.

use std::path::Path;

use crate::data::keys;
use crate::intact;

const MAGIC: &[u8] = b"LCSEAL1\n";

pub fn is_sealed(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

/// Encrypts `plain` with the data key (made the first time with `create`). None without a keyring.
pub fn seal(plain: &[u8], create: bool) -> Option<Vec<u8>> {
    let key = keys::get(keys::DATA, create).ok().flatten()?;
    let mut out = MAGIC.to_vec();
    out.extend(keys::seal(&key, plain));
    // Only kept when it opens again.
    if open(&out).as_deref() != Ok(plain) {
        return None;
    }
    Some(out)
}

/// Why a sealed file can't be opened.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fault {
    /// The keyring didn't answer: it may well open later.
    Silent,
    /// The key is missing or doesn't fit.
    Broken,
}

/// Decrypts a sealed file.
pub fn open(bytes: &[u8]) -> Result<Vec<u8>, Fault> {
    let data = bytes.strip_prefix(MAGIC).ok_or(Fault::Broken)?;
    let key = keys::get(keys::DATA, false).map_err(|_| Fault::Silent)?.ok_or(Fault::Broken)?;
    keys::open(&key, data).ok_or(Fault::Broken)
}

/// Reads a file that may be sealed: Ok(Some(plain)), Ok(None) when there's no file, Err when it can't be opened.
pub fn read(path: &Path) -> Result<Option<Vec<u8>>, Fault> {
    // (There, but it can't be read right now: asked again later, and never taken for "nothing saved".)
    let Some(bytes) = intact::bytes(path).map_err(|_| Fault::Silent)? else { return Ok(None) };
    if !is_sealed(&bytes) {
        return Ok(Some(bytes));
    }
    open(&bytes).map(Some)
}

/// Writes `plain` sealed when there's a data key (or one can be made), as plain JSON otherwise (as
/// Android does on a phone without one). A sealed file is never replaced by a plain one.
pub fn write(path: &Path, plain: &[u8]) -> bool {
    match seal(plain, true) {
        Some(s) => crate::data::prefs::write_private(path, &s),
        None if std::fs::read(path).is_ok_and(|b| is_sealed(&b)) => false,
        None => {
            crate::data::later::later(crate::data::saved::seal_now);
            crate::data::prefs::write_private(path, plain)
        }
    }
}

/// Only ever written sealed (caches): without the keyring nothing is written.
pub fn write_sealed_only(path: &Path, plain: &[u8]) -> bool {
    match seal(plain, true) {
        Some(s) => crate::data::prefs::write_private(path, &s),
        None => false,
    }
}
