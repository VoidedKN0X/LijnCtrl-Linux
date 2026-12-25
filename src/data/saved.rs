// SPDX-License-Identifier: GPL-3.0-only
//! Everything LijnCtrl remembers about where you travel (SavedData.kt, Favourites.kt, PlanHistory.kt):
//! saved stops and lines, the lines you chose to see per stop, recent routes, Home and Work, and which
//! disruptions you were already told about. Kept only on this phone, in one file encrypted with the
//! data key (saved.json, see sealed.rs).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::api::delijn::{LineKey, StopKey};
use crate::api::transitous::PlanPoint;
use crate::intact;
use crate::data::{keys, prefs, sealed};

/// A stop saved on the Stops tab.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SavedStop {
    pub entity: String,
    pub number: String,
    pub name: String,
    #[serde(default)]
    pub municipality: Option<String>,
    /// Your own name for it ("Home", "Work"), shown instead of the stop's name.
    #[serde(default)]
    pub nickname: Option<String>,
}

impl SavedStop {
    pub fn key(&self) -> StopKey {
        StopKey::new(self.entity.clone(), self.number.clone())
    }
    pub fn title(&self) -> String {
        self.nickname.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| self.name.clone())
    }
}

/// A line saved on the Stops tab.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SavedLine {
    pub entity: String,
    pub line: String,
    pub public_number: String,
    #[serde(default)]
    pub description: Option<String>,
}

impl SavedLine {
    pub fn key(&self) -> LineKey {
        LineKey::new(self.entity.clone(), self.line.clone())
    }
}

/// One end of a remembered route. "My location" is kept as just that, never as a position.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SavedPoint {
    pub name: String,
    #[serde(default)]
    pub latitude: f64,
    #[serde(default)]
    pub longitude: f64,
    #[serde(default)]
    pub stop_entity: Option<String>,
    #[serde(default)]
    pub stop_number: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub is_my_location: bool,
}

impl SavedPoint {
    pub fn to_point(&self) -> PlanPoint {
        if self.is_my_location {
            return PlanPoint::my_location();
        }
        let stop = match (&self.stop_entity, &self.stop_number) {
            (Some(e), Some(n)) => Some(StopKey::new(e.clone(), n.clone())),
            _ => None,
        };
        PlanPoint::at(&self.name, self.latitude, self.longitude, stop, self.detail.clone())
    }
    pub fn of(p: &PlanPoint) -> Self {
        Self {
            name: p.name.clone(),
            latitude: if p.is_my_location { 0.0 } else { p.lat },
            longitude: if p.is_my_location { 0.0 } else { p.lon },
            stop_entity: p.stop.as_ref().map(|s| s.entity.clone()),
            stop_number: p.stop.as_ref().map(|s| s.number.clone()),
            detail: p.detail.clone(),
            is_my_location: p.is_my_location,
        }
    }
    /// Same place, whatever the name: the stop, the position (to about 10 m), or "my location".
    pub fn identity(&self) -> String {
        if self.is_my_location {
            "me".into()
        } else if let Some(n) = &self.stop_number {
            format!("stop:{}/{n}", self.stop_entity.as_deref().unwrap_or(""))
        } else {
            format!("at:{:.4},{:.4}", self.latitude, self.longitude)
        }
    }
}

/// A route you planned: from, to, and when you last planned it (ms).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanHistoryEntry {
    pub from: SavedPoint,
    pub to: SavedPoint,
    pub planned_at: i64,
}

impl PlanHistoryEntry {
    pub fn key(&self) -> String {
        format!("{}>{}", self.from.identity(), self.to.identity())
    }
}

pub const HISTORY_MAX: usize = 15;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SavedData {
    pub stops: Vec<SavedStop>,
    pub lines: Vec<SavedLine>,
    /// Stop ("entity_number") to the lines shown there ("entity_line"), sorted.
    pub filters: BTreeMap<String, Vec<String>>,
    /// Recent routes, newest first.
    pub history: Vec<PlanHistoryEntry>,
    pub home: Option<SavedPoint>,
    pub work: Option<SavedPoint>,
    /// Disruptions already notified about.
    pub seen: Vec<String>,
    /// "Time to leave" reminders for the route between Home and Work.
    pub reminders: Vec<crate::leave::LeaveReminder>,
    /// Which of their moments have been dealt with.
    pub reminded: crate::leave::Handled,
}

impl SavedData {
    pub fn is_saved(&self, stop: &StopKey) -> bool {
        self.stops.iter().any(|s| &s.key() == stop)
    }
    pub fn filter(&self, stop: &StopKey) -> Vec<String> {
        self.filters.get(&stop.to_string()).cloned().unwrap_or_default()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Ready,
    /// The file is sealed and the key that opens it is missing or doesn't match.
    Unreadable,
    /// The keyring hasn't answered yet, so it isn't known what is saved.
    Silent,
}

static DATA: Mutex<Option<SavedData>> = Mutex::new(None);
static STATE: Mutex<State> = Mutex::new(State::Silent);

thread_local! {
    static WATCHERS: RefCell<Vec<(gtk::glib::WeakRef<gtk::Widget>, std::rc::Weak<dyn Fn()>)>> = const { RefCell::new(Vec::new()) };
}

fn path() -> std::path::PathBuf {
    prefs::dir().join("saved.json")
}

/// Reads the file (again). Call at start and for "Try again".
pub fn load() -> State {
    let (data, state) = match sealed::read(&path()) {
        Ok(Some(b)) => match intact::parse::<SavedData>(&path(), &b) {
            (d, intact::State::Good) => {
                // A file from before encryption is replaced by its encrypted copy.
                if !sealed::is_sealed(&std::fs::read(path()).unwrap_or_default()) {
                    sealed::write(&path(), &b);
                }
                (d, State::Ready)
            }
            // Only a part of it can't be read: the rest is written again, and a copy of all of it is kept.
            (d, intact::State::Damaged) if d != SavedData::default() => {
                if let Ok(j) = serde_json::to_vec(&d) {
                    sealed::write(&path(), &j);
                }
                (d, State::Ready)
            }
            _ => (SavedData::default(), State::Unreadable),
        },
        Ok(None) => (SavedData::default(), State::Ready),
        Err(sealed::Fault::Silent) => (SavedData::default(), State::Silent),
        Err(sealed::Fault::Broken) => (SavedData::default(), State::Unreadable),
    };
    *DATA.lock().unwrap() = Some(data);
    *STATE.lock().unwrap() = state;
    state
}

pub fn state() -> State {
    *STATE.lock().unwrap()
}

/// The file is encrypted when it's still an ordinary one and the keyring answers. False: not yet.
pub fn seal_now() -> bool {
    let ordinary = || matches!(intact::bytes(&path()), Ok(Some(b)) if !sealed::is_sealed(&b));
    if !ordinary() {
        return true;
    }
    // (Asked before the lock below: the window must never wait for the keyring.)
    if !keys::get(keys::DATA, true).is_ok_and(|k| k.is_some()) {
        return false;
    }
    // Held: a change that comes in between is written after this.
    let g = DATA.lock().unwrap();
    match g.as_ref().map(serde_json::to_vec) {
        Some(Ok(j)) if ordinary() && state() == State::Ready => sealed::write_sealed_only(&path(), &j),
        _ => true,
    }
}

/// "Start empty": the unreadable file is kept aside, not deleted. False: that didn't work, and nothing has changed.
pub fn start_empty() -> bool {
    if !set_aside(&path()) {
        return false;
    }
    *DATA.lock().unwrap() = Some(SavedData::default());
    *STATE.lock().unwrap() = State::Ready;
    true
}

/// Nothing is at [p] any more: what was there is kept as "<name>.unreadable-<time>". (Not to be seen is not gone.)
fn set_aside(p: &std::path::Path) -> bool {
    let gone = |p: &std::path::Path| p.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    let mut n = crate::time::now();
    let aside = loop {
        let a = p.with_extension(format!("unreadable-{n}"));
        if a.symlink_metadata().is_err() {
            break a;
        }
        n += 1;
    };
    gone(p) || (std::fs::rename(p, aside).is_ok() && gone(p))
}

#[cfg(test)]
#[test]
fn what_cant_be_set_aside_isnt_taken_for_gone() {
    use std::os::unix::fs::PermissionsExt;
    unsafe extern "C" {
        fn setfsuid(uid: u32) -> i32;
    }
    // (Also refused when the tests run as root.)
    unsafe { setfsuid(65534) };
    let d = std::env::temp_dir().join(format!("lijnctrl-aside-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("saved.json");
    assert!(set_aside(&p), "nothing there");
    std::fs::write(&p, b"x").unwrap();
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o500)).unwrap();
    assert!(!set_aside(&p));
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(p.exists() && set_aside(&p) && !p.exists());
    std::fs::write(&p, b"y").unwrap();
    assert!(set_aside(&p));
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2, "both are kept");
    std::fs::remove_dir_all(&d).unwrap();
}

/// Looks at the saved data without copying it (don't call back into this module from `f`).
pub fn read<T>(f: impl FnOnce(&SavedData) -> T) -> Option<T> {
    DATA.lock().unwrap().as_ref().map(f)
}

/// What is saved arrived after the start: the screens are told.
pub fn tell() {
    notify();
}

/// The saved data right now (any thread).
pub fn get() -> SavedData {
    DATA.lock().unwrap().clone().unwrap_or_default()
}

/// Changes the saved data and writes it. Nothing is written while the file can't be opened.
pub fn update(f: impl FnOnce(&mut SavedData)) -> bool {
    if state() != State::Ready {
        return false;
    }
    let mut leave_changed = false;
    let next = {
        let mut g = DATA.lock().unwrap();
        let d = g.get_or_insert_with(SavedData::default);
        let before = d.clone();
        f(d);
        if *d == before {
            return true;
        }
        if d.reminders != before.reminders || d.home != before.home || d.work != before.work {
            crate::leave::settle(&before, d, crate::time::now());
            leave_changed = true;
        }
        d.clone()
    };
    let ok = serde_json::to_vec(&next).map(|j| sealed::write(&path(), &j)).unwrap_or(false);
    notify();
    if leave_changed {
        // Whether LijnCtrl has to run for them, or NtfyCtrl wake it, follows what's saved.
        crate::alerts::apply();
    }
    ok
}

fn notify() {
    let list: Vec<_> = WATCHERS.with(|w| {
        let mut w = w.borrow_mut();
        w.retain(|(r, f)| r.upgrade().is_some() && f.strong_count() > 0);
        w.iter().filter_map(|(_, f)| f.upgrade()).collect()
    });
    for f in list {
        f();
    }
}

/// Calls `f` after every change while `owner` is alive (main thread).
pub fn watch(owner: &impl gtk::prelude::IsA<gtk::Widget>, f: impl Fn() + 'static) {
    use gtk::prelude::*;
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    WATCHERS.with(|w| w.borrow_mut().push((weak, crate::ui::release::tie(owner, std::rc::Rc::new(f) as std::rc::Rc<dyn Fn()>))));
}

// ---------------------------------------------------------------- favourites

pub fn toggle_stop(stop: SavedStop) {
    update(|d| {
        if d.stops.iter().any(|s| s.key() == stop.key()) {
            d.stops.retain(|s| s.key() != stop.key());
        } else {
            d.stops.push(stop);
        }
    });
}

pub fn remove_stop(stop: &StopKey) {
    update(|d| d.stops.retain(|s| &s.key() != stop));
}

pub fn rename_stop(stop: &StopKey, nickname: &str) {
    let n = nickname.trim().to_string();
    update(|d| {
        for s in d.stops.iter_mut().filter(|s| &s.key() == stop) {
            s.nickname = if n.is_empty() { None } else { Some(n.clone()) };
        }
    });
}

/// Moves a stop one place up (-1) or down (+1).
pub fn move_stop(stop: &StopKey, by: i64) {
    update(|d| {
        let Some(i) = d.stops.iter().position(|s| &s.key() == stop) else { return };
        let j = i as i64 + by;
        if j < 0 || j as usize >= d.stops.len() {
            return;
        }
        let s = d.stops.remove(i);
        d.stops.insert(j as usize, s);
    });
}

/// Keeps the stop's name up to date with what De Lijn calls it now.
pub fn refresh_name(stop: &StopKey, name: Option<&str>, municipality: Option<&str>) {
    let Some(name) = name.filter(|n| !n.trim().is_empty()) else { return };
    let d = get();
    if !d.stops.iter().any(|s| &s.key() == stop && (s.name != name || municipality.is_some_and(|m| s.municipality.as_deref() != Some(m)))) {
        return;
    }
    update(|d| {
        for s in d.stops.iter_mut().filter(|s| &s.key() == stop) {
            s.name = name.to_string();
            if let Some(m) = municipality {
                s.municipality = Some(m.to_string());
            }
        }
    });
}

pub fn toggle_line(line: SavedLine) {
    update(|d| {
        if d.lines.iter().any(|l| l.key() == line.key()) {
            d.lines.retain(|l| l.key() != line.key());
        } else {
            d.lines.push(line);
        }
    });
}

/// Shows only `lines` at `stop`; empty shows every line again.
pub fn set_filter(stop: &StopKey, lines: Vec<String>) {
    let mut lines = lines;
    lines.sort();
    lines.dedup();
    update(|d| {
        if lines.is_empty() {
            d.filters.remove(&stop.to_string());
        } else {
            d.filters.insert(stop.to_string(), lines);
        }
    });
}

// ---------------------------------------------------------------- routes and places

/// Puts the route at the top of the history, keeping the newest HISTORY_MAX.
pub fn add_history(from: &PlanPoint, to: &PlanPoint) {
    let e = PlanHistoryEntry { from: SavedPoint::of(from), to: SavedPoint::of(to), planned_at: crate::time::now_ms() };
    update(|d| {
        d.history.retain(|h| h.key() != e.key());
        d.history.insert(0, e);
        d.history.truncate(HISTORY_MAX);
    });
}

pub fn remove_history(key: &str) {
    update(|d| d.history.retain(|h| h.key() != key));
}

pub fn clear_history() {
    update(|d| d.history.clear());
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Slot {
    Home,
    Work,
}

pub fn place(slot: Slot) -> Option<SavedPoint> {
    let d = get();
    match slot {
        Slot::Home => d.home,
        Slot::Work => d.work,
    }
}

pub fn set_place(slot: Slot, point: Option<&PlanPoint>) {
    let saved = point.filter(|p| !p.is_my_location).map(SavedPoint::of);
    update(|d| match slot {
        Slot::Home => d.home = saved,
        Slot::Work => d.work = saved,
    });
}
