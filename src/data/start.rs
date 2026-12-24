// SPDX-License-Identifier: GPL-3.0-only
//! Reading what's stored encrypted at the start: the API keys and the saved stops. The keyring that
//! opens them can be slow, locked or silent, so they're read off the main thread; until they are
//! there LijnCtrl shows that it waits, changes nothing, and asks again by itself.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use crate::data::{apikey, guard, saved};

/// Something stored can't be read yet, because the keyring hasn't answered.
static WAITING: AtomicBool = AtomicBool::new(false);
/// One thread asks at a time.
static ASKING: AtomicBool = AtomicBool::new(false);
/// Ends the pause before the next question.
static NOW: std::sync::Mutex<Option<mpsc::Sender<()>>> = std::sync::Mutex::new(None);

pub fn waiting() -> bool {
    WAITING.load(Ordering::SeqCst)
}

/// At the start: comes back when everything is read, or after two seconds; the rest then arrives
/// later.
pub fn run() {
    WAITING.store(true, Ordering::SeqCst);
    let (tx, rx) = mpsc::channel();
    ask(Some(tx));
    let _ = rx.recv_timeout(Duration::from_secs(2));
}

/// A stored key couldn't be read after all: asked again until it can.
pub fn again() {
    WAITING.store(true, Ordering::SeqCst);
    ask(None);
}

/// "Try again", or the app came back in front.
pub fn try_now() {
    if waiting() {
        guard::ask_again();
        if let Some(n) = NOW.lock().unwrap().as_ref() {
            let _ = n.send(());
        }
    }
}

fn ask(started: Option<mpsc::Sender<()>>) {
    if ASKING.swap(true, Ordering::SeqCst) {
        return;
    }
    let (tx, now) = mpsc::channel();
    *NOW.lock().unwrap() = Some(tx);
    std::thread::spawn(move || {
        let mut wait = 5;
        loop {
            let keys = apikey::init();
            if saved::load() != saved::State::Silent && keys {
                break;
            }
            let _ = now.recv_timeout(Duration::from_secs(wait));
            while now.try_recv().is_ok() {}
            wait = (wait * 2).min(60);
        }
        ASKING.store(false, Ordering::SeqCst);
        WAITING.store(false, Ordering::SeqCst);
        // The start doesn't wait for it any more: the screens and the alerts are told.
        if started.is_none_or(|s| s.send(()).is_err()) {
            gtk::glib::MainContext::default().invoke(|| {
                saved::tell();
                crate::alerts::apply();
                if let Some(w) = crate::ui::window::Window::current() {
                    w.show_root();
                }
            });
        }
    });
}
