// SPDX-License-Identifier: GPL-3.0-only
//! The De Lijn API key and the GTFS Realtime key in a file for another device, always encrypted with a
//! password (KeysFile.kt). The same file on Android and Linux.
//!
//! A small JSON object: `app` ("LijnCtrl-keys", so LijnCtrl's settings import never takes it for a
//! settings file), `format`, `kdf` (`name`, `iterations`, `salt`), `cipher`, `nonce`, `data` and
//! `check`; bytes are Base64. `data` is `{"apiKey":…,"gtfsKey":…}` sealed with AES-256-GCM, with
//! everything before it ([header]) as additional data. The key comes from the password (Unicode NFC,
//! UTF-8) with PBKDF2-HMAC-SHA256. `check` is the SHA-256 of the header and the data as they stand in
//! the file: it says nothing about the keys or the password, and tells a damaged file from a wrong
//! password.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Digest;

const APP: &str = "LijnCtrl-keys";
const FORMAT: u64 = 1;
pub const MIN_PASSWORD: usize = 8;
/// Biggest file read: a keys file is well under a kilobyte.
pub const MAX_BYTES: u64 = 16 * 1024;
const KDF: &str = "PBKDF2-HMAC-SHA256";
const CIPHER: &str = "AES-256-GCM";
const ITERATIONS: u32 = 600_000;
/// More would keep the phone busy for a long time: a file that asks for it isn't from LijnCtrl.
const MAX_ITERATIONS: u32 = 2_000_000;
const TAG: usize = 16;
const MAX_KEY: usize = 512;

/// The keys in a keys file. No Debug that shows them.
#[derive(Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ApiKeys {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gtfs_key: Option<String>,
}

impl std::fmt::Debug for ApiKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ApiKeys")
    }
}

impl ApiKeys {
    pub fn is_empty(&self) -> bool {
        self.api_key.is_none() && self.gtfs_key.is_none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    NotKeysFile,
    TooNew,
    Damaged,
    WrongPassword,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasswordProblem {
    TooShort,
    Mismatch,
}

/// A file that was read and looks whole; [open] needs the password.
#[derive(Debug, Clone)]
pub struct Sealed {
    iterations: u32,
    salt: [u8; 16],
    nonce: [u8; 12],
    data: Vec<u8>,
    header: String,
}

/// One keyboard writes é as one character, another as e and an accent: the same password on both.
fn normal(password: &str) -> String {
    gtk::glib::normalize(password, gtk::glib::NormalizeMode::DefaultCompose).into()
}

/// None when `password` and its `repeat` can be used; otherwise what's wrong. Counted in characters.
pub fn password_problem(password: &str, repeat: &str) -> Option<PasswordProblem> {
    let p = normal(password);
    if p.chars().count() < MIN_PASSWORD {
        Some(PasswordProblem::TooShort)
    } else if p != normal(repeat) {
        Some(PasswordProblem::Mismatch)
    } else {
        None
    }
}

fn header(iterations: u32, salt: &[u8], nonce: &[u8]) -> String {
    [APP, &FORMAT.to_string(), KDF, &iterations.to_string(), &STANDARD.encode(salt), CIPHER, &STANDARD.encode(nonce)].join("\n")
}

fn check(header: &str, data: &[u8]) -> String {
    STANDARD.encode(sha2::Sha256::digest(format!("{header}\n{}", STANDARD.encode(data))))
}

fn cipher(password: &str, salt: &[u8], iterations: u32) -> Aes256Gcm {
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(normal(password).as_bytes(), salt, iterations, &mut key);
    let c = Aes256Gcm::new_from_slice(&key).expect("32 bytes");
    crate::data::guard::wipe(&mut key);
    c
}

/// The file with `keys`. Slow on purpose (the password), so off the main thread. It was opened again
/// before it's returned; None when that failed.
pub fn seal(keys: &ApiKeys, password: &str) -> Option<String> {
    if keys.is_empty() || password_problem(password, password).is_some() {
        return None;
    }
    let (mut salt, mut nonce) = ([0u8; 16], [0u8; 12]);
    rand::rngs::OsRng.fill_bytes(&mut salt);
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let header = header(ITERATIONS, &salt, &nonce);
    let c = cipher(password, &salt, ITERATIONS);
    let plain = serde_json::to_vec(keys).ok()?;
    let data = c.encrypt(Nonce::from_slice(&nonce), Payload { msg: &plain, aad: header.as_bytes() }).ok()?;
    let file = json!({
        "app": APP,
        "format": FORMAT,
        "kdf": { "name": KDF, "iterations": ITERATIONS, "salt": STANDARD.encode(salt) },
        "cipher": CIPHER,
        "nonce": STANDARD.encode(nonce),
        "data": STANDARD.encode(&data),
        "check": check(&header, &data),
    });
    let text = serde_json::to_string_pretty(&file).ok()? + "\n";
    let back = open_with(&parse(&text).ok()?, &c).ok()?;
    (back == *keys).then_some(text)
}

fn bytes<const N: usize>(v: &Value) -> Option<[u8; N]> {
    STANDARD.decode(v.as_str()?).ok()?.try_into().ok()
}

/// Looks at the file without its password.
pub fn parse(text: &str) -> Result<Sealed, Problem> {
    let Ok(o) = serde_json::from_str::<Value>(text) else {
        // Cut off or damaged, it is no JSON any more, but it may still say what it was.
        return Err(if text.trim_start().starts_with('{') && text.contains(&format!("\"{APP}\"")) { Problem::Damaged } else { Problem::NotKeysFile });
    };
    if o["app"].as_str() != Some(APP) {
        return Err(Problem::NotKeysFile);
    }
    match o["format"].as_f64() {
        Some(n) if n > FORMAT as f64 => return Err(Problem::TooNew),
        Some(n) if n == FORMAT as f64 => {}
        _ => return Err(Problem::Damaged),
    }
    let kdf = &o["kdf"];
    if kdf["name"].as_str() != Some(KDF) || o["cipher"].as_str() != Some(CIPHER) {
        return Err(Problem::Damaged);
    }
    let read = || {
        let iterations = kdf["iterations"].as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| (ITERATIONS..=MAX_ITERATIONS).contains(n))?;
        let (salt, nonce) = (bytes::<16>(&kdf["salt"])?, bytes::<12>(&o["nonce"])?);
        let data = STANDARD.decode(o["data"].as_str()?).ok().filter(|d| d.len() > TAG)?;
        let header = header(iterations, &salt, &nonce);
        (o["check"].as_str() == Some(check(&header, &data).as_str())).then_some(Sealed { iterations, salt, nonce, data, header })
    };
    read().ok_or(Problem::Damaged)
}

/// The keys in `file`. Slow on purpose, so off the main thread.
pub fn open(file: &Sealed, password: &str) -> Result<ApiKeys, Problem> {
    open_with(file, &cipher(password, &file.salt, file.iterations))
}

fn open_with(file: &Sealed, c: &Aes256Gcm) -> Result<ApiKeys, Problem> {
    let plain = c.decrypt(Nonce::from_slice(&file.nonce), Payload { msg: &file.data, aad: file.header.as_bytes() }).map_err(|_| Problem::WrongPassword)?;
    let keys: ApiKeys = serde_json::from_slice(&plain).map_err(|_| Problem::Damaged)?;
    // Keys are sent in a request's header: visible ASCII, nothing else.
    let usable = |k: &Option<String>| k.as_ref().is_none_or(|k| (1..=MAX_KEY).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_graphic()));
    if keys.is_empty() || !usable(&keys.api_key) || !usable(&keys.gtfs_key) {
        return Err(Problem::Damaged);
    }
    Ok(keys)
}

/// Reads a file the user picked: nothing bigger than a keys file can be.
pub fn read(path: &std::path::Path) -> Result<Sealed, Problem> {
    use std::io::Read;
    let mut raw = vec![];
    // Only an ordinary file: a pipe would never end.
    let ok = std::fs::metadata(path).is_ok_and(|m| m.is_file()) && std::fs::File::open(path).and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut raw)).is_ok();
    if !ok || raw.len() as u64 > MAX_BYTES {
        return Err(Problem::NotKeysFile);
    }
    parse(std::str::from_utf8(&raw).map_err(|_| Problem::NotKeysFile)?)
}

/// Writes the file in one step, readable by this user only. False: nothing was written, nothing half is
/// left behind, and a file that was there under this name is as it was.
pub fn write(path: &std::path::Path, text: &str) -> bool {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return false };
    let tmp = path.with_file_name(format!(".{name}.{:08x}.part", rand::random::<u32>()));
    let written = || -> std::io::Result<bool> {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        if std::fs::read(&tmp)? != text.as_bytes() {
            return Ok(false);
        }
        std::fs::rename(&tmp, path)?;
        Ok(true)
    };
    let ok = written().unwrap_or(false);
    if !ok {
        let _ = std::fs::remove_file(&tmp);
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWORD: &str = "correct horse";

    fn both() -> ApiKeys {
        ApiKeys { api_key: Some("0123456789abcdef0123456789abcdef".into()), gtfs_key: Some("fedcba9876543210fedcba9876543210".into()) }
    }

    fn problem(text: &str) -> Problem {
        parse(text).err().expect("refused")
    }

    /// The file with one value changed.
    fn with(text: &str, change: impl Fn(&mut Value)) -> String {
        let mut v: Value = serde_json::from_str(text).unwrap();
        change(&mut v);
        v.to_string()
    }

    #[test]
    fn round_trip_and_a_wrong_password() {
        let text = seal(&both(), PASSWORD).unwrap();
        assert!(!text.contains("0123456789abcdef"));
        let f = parse(&text).unwrap();
        assert_eq!(open(&f, PASSWORD), Ok(both()));
        assert_eq!(open(&f, "correct horsf"), Err(Problem::WrongPassword));
        assert_eq!(open(&f, ""), Err(Problem::WrongPassword));
        assert_eq!(format!("{:?}", both()), "ApiKeys");
        // The settings import refuses it, also the one in earlier versions (it looks at `app`).
        assert_eq!(crate::data::backup::parse(&text).err(), Some(crate::data::backup::ImportError::NotValid));
    }

    #[test]
    fn one_key_only() {
        for keys in [ApiKeys { gtfs_key: None, ..both() }, ApiKeys { api_key: None, ..both() }] {
            assert_eq!(open(&parse(&seal(&keys, PASSWORD).unwrap()).unwrap(), PASSWORD), Ok(keys));
        }
        assert_eq!(seal(&ApiKeys::default(), PASSWORD), None);
    }

    #[test]
    fn passwords() {
        assert_eq!(password_problem("1234567", "1234567"), Some(PasswordProblem::TooShort));
        assert_eq!(password_problem("12345678", "12345679"), Some(PasswordProblem::Mismatch));
        assert_eq!(password_problem("ééééééé", "ééééééé"), Some(PasswordProblem::TooShort));
        assert_eq!(password_problem("e\u{301}t\u{e9} 🚋 12", "\u{e9}te\u{301} 🚋 12"), None);
        assert_eq!(seal(&both(), "1234567"), None);
        let f = parse(&seal(&both(), "\u{e9}t\u{e9} à Gand 🚋").unwrap()).unwrap();
        assert_eq!(open(&f, "e\u{301}te\u{301} a\u{300} Gand 🚋"), Ok(both()));
        assert_eq!(open(&f, "ete a Gand 🚋"), Err(Problem::WrongPassword));
    }

    #[test]
    fn damaged_and_cut_off() {
        let text = seal(&both(), PASSWORD).unwrap();
        // Anything cut off is refused before the password is asked, and says so once the file says what it is.
        for n in (0..text.trim_end().len()).step_by(7) {
            let p = problem(&text[..n]);
            assert!(p == Problem::Damaged || p == Problem::NotKeysFile);
        }
        assert_eq!(problem(&text[..text.len() - 20]), if text[..text.len() - 20].contains(APP) { Problem::Damaged } else { Problem::NotKeysFile });
        let other = parse(&seal(&both(), PASSWORD).unwrap()).unwrap();
        assert_eq!(problem(&with(&text, |v| v["data"] = STANDARD.encode(&other.data).into())), Problem::Damaged);
        assert_eq!(problem(&with(&text, |v| v["nonce"] = STANDARD.encode(other.nonce).into())), Problem::Damaged);
        assert_eq!(problem(&with(&text, |v| v["kdf"]["salt"] = STANDARD.encode(other.salt).into())), Problem::Damaged);
        assert_eq!(problem(&with(&text, |v| v["kdf"]["salt"] = "AAAA".into())), Problem::Damaged);
        assert_eq!(problem(&with(&text, |v| v["data"] = "".into())), Problem::Damaged);
        assert_eq!(problem(&with(&text, |v| v["cipher"] = Value::Null)), Problem::Damaged);
        assert_eq!(problem("{\"app\":\"LijnCtrl-keys\"}"), Problem::Damaged);
    }

    #[test]
    fn the_header_is_sealed_in() {
        // Changed with a check that fits: the encryption itself still refuses it.
        let text = seal(&both(), PASSWORD).unwrap();
        let f = parse(&text).unwrap();
        let forged = with(&text, |v| {
            v["kdf"]["iterations"] = (ITERATIONS + 1).into();
            v["check"] = check(&header(ITERATIONS + 1, &f.salt, &f.nonce), &f.data).into();
        });
        assert_eq!(open(&parse(&forged).unwrap(), PASSWORD), Err(Problem::WrongPassword));
    }

    #[test]
    fn newer_and_foreign_files() {
        let text = seal(&both(), PASSWORD).unwrap();
        assert_eq!(problem(&with(&text, |v| v["format"] = 2.into())), Problem::TooNew);
        assert_eq!(problem("{\"app\":\"LijnCtrl-keys\",\"format\":99999999999999999999,\"kdf\":\"new\"}"), Problem::TooNew);
        assert_eq!(problem("{\"app\":\"LijnCtrl\",\"format\":1}"), Problem::NotKeysFile);
        assert_eq!(problem("[1]"), Problem::NotKeysFile);
        assert_eq!(problem(""), Problem::NotKeysFile);
        assert_eq!(problem(&"[".repeat(16_000)), Problem::NotKeysFile);
        assert_eq!(problem(&format!("{{\"app\":\"LijnCtrl-keys\",\"x\":{}", "[".repeat(16_000))), Problem::Damaged);
    }

    #[test]
    fn a_file_that_would_keep_the_phone_busy_is_refused() {
        let text = seal(&both(), PASSWORD).unwrap();
        for n in [json!(0), json!(1000), json!(599_999), json!(2_000_001), json!(4_294_967_296u64), json!(-1), json!(1e300), json!("600000")] {
            let start = std::time::Instant::now();
            assert_eq!(problem(&with(&text, |v| v["kdf"]["iterations"] = n.clone())), Problem::Damaged);
            assert!(start.elapsed().as_millis() < 100);
        }
    }

    #[test]
    fn files_on_disk() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("lijnctrl-keysfile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lijnctrl-keys.json");
        std::fs::write(&path, "before").unwrap();
        let text = seal(&both(), PASSWORD).unwrap();
        assert!(write(&path, &text));
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(open(&read(&path).unwrap(), PASSWORD), Ok(both()));
        // A place that can't be written to: what was there stays, and nothing half is left.
        let folder = dir.join("taken");
        std::fs::create_dir_all(folder.join("x")).unwrap();
        assert!(!write(&folder, &text));
        assert!(!write(&dir.join("no/such/folder.json"), &text));
        assert!(std::fs::read_dir(&dir).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".part")));
        std::fs::write(&path, "x".repeat(MAX_BYTES as usize + 1)).unwrap();
        assert_eq!(read(&path).err(), Some(Problem::NotKeysFile));
        assert_eq!(read(&dir).err(), Some(Problem::NotKeysFile));
        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        assert_eq!(read(&path).err(), Some(Problem::NotKeysFile));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Made by LijnCtrl for Android and for Linux (made-up keys): both apps have the same two files.
    #[test]
    fn files_from_both_apps() {
        for text in [include_str!("../../data/test/keys-android.json"), include_str!("../../data/test/keys-linux.json")] {
            let f = parse(text).unwrap();
            assert_eq!(open(&f, "\u{e9}t\u{e9} à Gand 🚋 2026"), Ok(both()));
            assert_eq!(open(&f, "wrong password"), Err(Problem::WrongPassword));
        }
    }

    /// Makes the Linux file of [files_from_both_apps]: KEYSFILE_OUT=<path> cargo test -- --ignored make_the_linux_file
    #[test]
    #[ignore]
    fn make_the_linux_file() {
        std::fs::write(std::env::var("KEYSFILE_OUT").unwrap(), seal(&both(), "\u{e9}t\u{e9} à Gand 🚋 2026").unwrap()).unwrap();
    }
}
