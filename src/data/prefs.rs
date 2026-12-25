// SPDX-License-Identifier: GPL-3.0-only
//! The app's settings (AppSettings.kt): a JSON file in ~/.config/lijnctrl. Not secret: the API keys
//! live in apikey.rs, the lock's keys in lock.rs, and saved stops in saved.rs (encrypted).

use std::cell::RefCell;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::intact::{self, State};

pub const NEARBY_RADII: [u32; 5] = [500, 750, 1000, 1500, 2000];

/// Language for disruption messages: (setting name, De Lijn's key, label).
pub const MESSAGE_LANGUAGES: [(&str, &str, &str); 4] = [("ENGLISH", "engels", "English"), ("DUTCH", "nederlands", "Nederlands"), ("FRENCH", "frans", "Français"), ("GERMAN", "duits", "Deutsch")];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Prefs {
    /// "system", "light", "dark" or "black".
    pub theme: String,
    /// "Colour from wallpaper" (on by default since Ctrl Island): the tones come from the phone's
    /// accent colour instead of LijnCtrl's yellow. A new key, so the old switch (off by default
    /// before) doesn't carry over, as on Android.
    pub wallpaper_colour: bool,
    /// Solid panels instead of glass.
    pub reduce_transparency: bool,
    /// "MINUTES" ("4 min") or "CLOCK" ("14:32").
    pub time_style: String,
    /// The disruption message language you picked (ENGLISH, DUTCH, …); None follows the phone.
    pub message_language: Option<String>,
    /// Distance for Nearby, in metres.
    pub nearby_radius: u32,
    /// Route planning, address search and other operators' departures through Transitous. Off until you turn it on.
    pub use_transitous: bool,
    /// Remember the routes you plan (from and to only). On by default.
    pub plan_history: bool,
    /// Notify about new disruptions on saved stops and lines (every half hour). Off by default.
    pub disruption_alerts: bool,
    /// "Run in the background": LijnCtrl keeps running after its window closes and starts at login
    /// while alerts need it. Off: nothing runs while it's closed.
    pub run_in_background: bool,
    /// App lock: "IMMEDIATELY", "MINUTE_1", "MINUTES_5", "MINUTES_15", "HOUR_1" or "RESTART".
    pub lock_timeout: String,
    /// GeoClue gave LijnCtrl a position once, so Nearby looks straight away when it opens.
    pub location_allowed: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            wallpaper_colour: true,
            reduce_transparency: false,
            time_style: "MINUTES".into(),
            message_language: None,
            nearby_radius: 1000,
            use_transitous: false,
            plan_history: true,
            disruption_alerts: false,
            run_in_background: true,
            lock_timeout: "IMMEDIATELY".into(),
            location_allowed: false,
        }
    }
}

impl Prefs {
    pub fn lock_timeout_secs(&self) -> Option<i64> {
        match self.lock_timeout.as_str() {
            "MINUTE_1" => Some(60),
            "MINUTES_5" => Some(300),
            "MINUTES_15" => Some(900),
            "HOUR_1" => Some(3600),
            "RESTART" => None,
            _ => Some(0),
        }
    }
    pub fn clock_times(&self) -> bool {
        self.time_style == "CLOCK"
    }
    /// The message language's setting name: the one you picked, or the phone's (en/nl/fr/de).
    pub fn message_language_name(&self) -> &'static str {
        if let Some(l) = &self.message_language {
            if let Some((n, _, _)) = MESSAGE_LANGUAGES.iter().find(|(n, _, _)| n == l) {
                return n;
            }
        }
        match crate::i18n::language() {
            "nl" => "DUTCH",
            "fr" => "FRENCH",
            "de" => "GERMAN",
            _ => "ENGLISH",
        }
    }
    /// De Lijn's key for the message language ("engels", "nederlands", …).
    pub fn message_language_key(&self) -> &'static str {
        let n = self.message_language_name();
        MESSAGE_LANGUAGES.iter().find(|(x, _, _)| *x == n).map(|(_, k, _)| *k).unwrap_or("engels")
    }
}

pub fn dir() -> PathBuf {
    gtk::glib::user_config_dir().join("lijnctrl")
}

fn path() -> PathBuf {
    dir().join("settings.json")
}

thread_local! {
    static CACHE: RefCell<Option<Prefs>> = const { RefCell::new(None) };
    static WATCHERS: RefCell<Vec<(gtk::glib::WeakRef<gtk::Widget>, std::rc::Weak<dyn Fn(&Prefs)>)>> = const { RefCell::new(Vec::new()) };
}

/// Reads the settings file. What can't be read is as it was at first, and what might have been
/// turned off for your privacy stays off.
fn read_file() -> (Prefs, State) {
    let (mut p, state) = intact::load_checked::<Prefs>(&path());
    if state.suspect() {
        p.plan_history = false;
        p.use_transitous = false;
        p.location_allowed = false;
    }
    (p, state)
}

pub fn load() -> Prefs {
    if let Some(p) = CACHE.try_with(|c| c.borrow().clone()).ok().flatten() {
        return p;
    }
    let (p, state) = read_file();
    if state == State::Damaged {
        // (A copy of the file as it was is kept, intact.rs.)
        if let Ok(j) = serde_json::to_vec_pretty(&p) {
            write_private(&path(), &j);
        }
    }
    let _ = CACHE.try_with(|c| c.replace(Some(p.clone())));
    p
}

/// Replaces a file in one step, readable only by you (intact.rs).
pub fn write_private(path: &std::path::Path, bytes: &[u8]) -> bool {
    intact::write(path, bytes).is_ok()
}

pub fn save(p: &Prefs) {
    if let Ok(j) = serde_json::to_vec_pretty(p) {
        write_private(&path(), &j);
    }
    let _ = CACHE.try_with(|c| c.replace(Some(p.clone())));
    let list: Vec<_> = WATCHERS.with(|w| {
        let mut w = w.borrow_mut();
        w.retain(|(r, f)| r.upgrade().is_some() && f.strong_count() > 0);
        w.iter().filter_map(|(_, f)| f.upgrade()).collect()
    });
    for f in list {
        f(p);
    }
}

/// Changes the settings with `f` and saves them.
pub fn update(f: impl FnOnce(&mut Prefs)) -> Prefs {
    let mut p = load();
    f(&mut p);
    save(&p);
    p
}

/// Calls `f` after every change while `owner` is alive.
pub fn watch(owner: &impl gtk::prelude::IsA<gtk::Widget>, f: impl Fn(&Prefs) + 'static) {
    use gtk::prelude::*;
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    WATCHERS.with(|w| w.borrow_mut().push((weak, crate::ui::release::tie(owner, std::rc::Rc::new(f) as std::rc::Rc<dyn Fn(&Prefs)>))));
}
