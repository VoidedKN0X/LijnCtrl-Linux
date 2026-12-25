// SPDX-License-Identifier: GPL-3.0-only
//! "Forgot PIN?": everything LijnCtrl keeps goes, the app lock last.
//!
//! That a reset has started is written down before anything else, in a file that survives the app
//! being killed. The lock only comes off when the rest is done, and a reset that was cut off is
//! finished at the next start, before a window shows (main.rs).

use std::path::{Path, PathBuf};

use crate::data::{guard, keys, lock, prefs};

const MARKER: &str = "reset-started";
/// The lock's own files (intact.rs) and the marker: they go last.
const KEEP: [&str; 5] = ["lock.json", "lock.json.copy", "lock.json.tries", "lock.json.writer", MARKER];

fn marker() -> PathBuf {
    prefs::dir().join(MARKER)
}

/// Makes a file made or removed next to the marker survive a power cut.
fn sync_dir() {
    if let Some(d) = marker().parent().and_then(|d| std::fs::File::open(d).ok()) {
        let _ = d.sync_all();
    }
}

/// A reset was started and not finished.
pub fn pending() -> bool {
    marker().exists()
}

/// Writes down that a reset has started. False: it can't be, so nothing may be deleted yet.
pub fn begin() -> bool {
    let ok = guard::write_private(&marker(), b"1").is_ok();
    sync_dir();
    if ok {
        test_kill("started");
    }
    ok
}

/// The right PIN was given after all (a reset that couldn't delete everything): what is left stays.
pub fn cancel() {
    if pending() {
        let _ = std::fs::remove_file(marker());
        sync_dir();
    }
}

/// Test builds: CTRL_TEST_RESET_KILL=<step> ends the app on the spot at that step.
fn test_kill(step: &str) {
    if hook!("CTRL_TEST_RESET_KILL").as_deref() == Ok(step) {
        std::process::abort();
    }
}

/// "Forgot PIN?" was confirmed: writes that down and starts LijnCtrl again, which erases before
/// anything else of it runs (so nothing can write a file back) and then goes on as if it was just
/// installed. Comes back only when that couldn't be done: nothing was deleted then.
pub fn run() -> bool {
    if !begin() {
        return false;
    }
    crate::alerts::forget();
    use std::os::unix::process::CommandExt;
    // Takes this process's place, without its arguments.
    let e = std::process::Command::new(crate::alerts::installed_exe()).exec();
    eprintln!("LijnCtrl couldn't start again: {e}");
    cancel();
    false
}

/// At the start, before anything else: finishes a reset that was started. False: something couldn't
/// be deleted, so the lock is still on (the lock screen says so).
pub fn finish() -> bool {
    if !erase() {
        return false;
    }
    test_kill("erased");
    if !lock::disable() {
        return false;
    }
    test_kill("unlocked");
    crate::intact::forget(&prefs::dir());
    cancel();
    true
}

/// Everything LijnCtrl keeps on this phone, except the app lock and the marker.
fn erase() -> bool {
    use gtk::glib;
    let id = crate::app_id();
    // Its places in files of the system and of NtfyCtrl.
    let _ = std::fs::remove_file(glib::user_config_dir().join("autostart").join(format!("{id}.Background.desktop")));
    let _ = std::fs::remove_file(glib::user_config_dir().join("ntfyctrl/apps.d").join(format!("{id}.json")));
    crate::data::shortcuts::forget();
    let config = empty(&prefs::dir(), &KEEP);
    let data = empty(&glib::user_data_dir().join("lijnctrl"), &[]);
    let cache = empty(&glib::user_cache_dir().join("lijnctrl"), &[]);
    // The keys that opened what was just deleted.
    keys::delete(keys::CREDENTIALS);
    keys::delete(keys::DATA);
    config && data && cache
}

/// Empties a folder of the app's own, except the names in `keep`. True when nothing else is left.
fn empty(dir: &Path, keep: &[&str]) -> bool {
    let list = match std::fs::read_dir(dir) {
        Ok(l) => l,
        Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
    };
    let mut all = true;
    for e in list.flatten() {
        if e.file_name().to_str().is_some_and(|n| keep.contains(&n)) {
            continue;
        }
        let p = e.path();
        let gone = if e.file_type().is_ok_and(|t| t.is_dir()) { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        all &= gone.is_ok() || p.symlink_metadata().is_err();
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empties_all_but_what_stays() {
        let d = std::env::temp_dir().join(format!("lijnctrl-reset-{}", std::process::id()));
        std::fs::create_dir_all(d.join("notify/deep")).unwrap();
        for f in ["lock.json", MARKER, "settings.json", "saved.json", ".keys.json.tmp", "notify/deep/a.json"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        assert!(empty(&d, &KEEP));
        let mut left: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["lock.json", MARKER]);
        std::fs::remove_dir_all(&d).unwrap();
        assert!(empty(&d, &[]), "a folder that isn't there is empty");
    }
}
