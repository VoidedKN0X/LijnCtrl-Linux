// SPDX-License-Identifier: GPL-3.0-only
//! Alerts (BusAlerts.kt, AlertTiming.kt, DisruptionAlerts.kt, TripGuideService.kt, Notifications.kt).
//!
//! - "Your bus leaves in X minutes": set from a trip page. LijnCtrl keeps running while one is set
//!   (and starts at login while one is waiting), wakes up a few times on the way (15, 5 and 1 minute
//!   before the alert), refreshes the departure's live time, moves the alert with it, and finally
//!   notifies, or says the trip was cancelled.
//! - Disruption alerts: every half hour, new disruptions on your saved stops and lines. Needs the app
//!   lock off (with it on, the API key is sealed with your PIN and can't be read in the background).
//! - "Time to leave" reminders for the route between Home and Work (LeaveReminders.kt; the timing is
//!   in leave.rs): on the days and at the time you chose. They need no key and no connection; with
//!   Transitous on and a connection, the reminder also names the first departure.
//! - Trip guidance: one notification, kept up to date, that says what's next, with an alert when to
//!   leave, when your bus or tram is about to arrive and when to get off.
//!
//! With the app lock on, alerts and guidance keep a copy of the API key in memory (never on storage)
//! while they run, so they can check live times after LijnCtrl locks.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use serde::{Deserialize, Serialize};

use crate::api::delijn::{self, LineKey, StopKey};
use crate::api::departures::{self, Departure};
use crate::api::gtfs::{self, LiveTarget};
use crate::api::transitous::{self, distance_metres, Journey, JourneyLeg, LegMode};
use crate::data::{apikey, lock, prefs, saved};
use crate::i18n::{f, t};
use crate::{leave, rt, time};

thread_local! {
    static APP: RefCell<Option<adw::Application>> = const { RefCell::new(None) };
    static HELD: RefCell<Option<gio::ApplicationHoldGuard>> = const { RefCell::new(None) };
    static CHECKING: Cell<bool> = const { Cell::new(false) };
    static DISRUPTION_TIMER: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
    /// When each leave reminder still on screen was shown.
    static LEAVE_SHOWN: RefCell<Vec<(bool, i64)>> = const { RefCell::new(Vec::new()) };
    static GUIDE: RefCell<Option<Rc<Guide>>> = const { RefCell::new(None) };
    static WATCHERS: RefCell<Vec<(glib::WeakRef<gtk::Widget>, std::rc::Weak<dyn Fn()>)>> = const { RefCell::new(Vec::new()) };
}

fn app() -> Option<adw::Application> {
    APP.with(|a| a.borrow().clone())
}

fn notify(id: &str, title: &str, body: &str, priority: gio::NotificationPriority, open: &str, stop_button: bool) {
    let Some(app) = app() else { return };
    // Through NtfyCtrl when it does the background work (a tap then reaches LijnCtrl even after the
    // process that sent it has ended); otherwise the system's own way, as before.
    let mut n = crate::ntfyctrl::Note::new(title);
    if !body.is_empty() {
        n.set_body(Some(body));
    }
    n.set_priority(priority);
    n.set_icon(&gio::ThemedIcon::new("com.vknxworks.LijnCtrl"));
    n.set_default_action_and_target_value("app.open", Some(&open.to_variant()));
    if stop_button {
        n.add_button(t("Stop"), "app.guide-stop");
    }
    crate::ntfyctrl::send(&app, Some(id), &n);
}

/// Calls `f` when bus alerts or guidance change, while `owner` is alive.
pub fn watch(owner: &impl IsA<gtk::Widget>, f: impl Fn() + 'static) {
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    WATCHERS.with(|w| w.borrow_mut().push((weak, crate::ui::release::tie(owner, std::rc::Rc::new(f) as std::rc::Rc<dyn Fn()>))));
}

fn changed() {
    let list: Vec<_> = WATCHERS.with(|w| {
        let mut w = w.borrow_mut();
        w.retain(|(r, f)| r.upgrade().is_some() && f.strong_count() > 0);
        w.iter().filter_map(|(_, f)| f.upgrade()).collect()
    });
    for f in list {
        f();
    }
    apply();
}

// ---------------------------------------------------------------- timing (AlertTiming.kt)

pub mod timing {
    /// Wake-ups before the alert time, farthest first (seconds).
    pub const LEADS: [i64; 3] = [15 * 60, 5 * 60, 60];
    /// Close enough to the alert time to go off now.
    pub const GRACE: i64 = 30;
    /// The bus is taken to have left this long after its time.
    pub const GONE_AFTER: i64 = 60;
    /// A trip expected within this time must be listed at the stop.
    pub const LISTED_WITHIN: i64 = 25 * 60;
    pub const MAX_MISSES: u32 = 3;
    pub const RETRY: i64 = 60;

    #[derive(Debug, PartialEq, Clone, Copy)]
    pub enum Step {
        Notify(i64),
        CheckAt(i64),
        Cancelled,
        Left,
        Lost,
    }

    pub fn alert_time(departure: i64, minutes_before: i64) -> i64 {
        departure - minutes_before * 60
    }

    /// Whole minutes from `now` to `departure`, rounded, never below 0.
    pub fn minutes_left(now: i64, departure: i64) -> i64 {
        let s = departure - now;
        if s <= 0 { 0 } else { (s + 30) / 60 }
    }

    pub fn next(now: i64, minutes_before: i64, departure: i64, cancelled: bool) -> Step {
        if cancelled {
            return Step::Cancelled;
        }
        if now > departure + GONE_AFTER {
            return Step::Left;
        }
        let alert = alert_time(departure, minutes_before);
        if now >= alert - GRACE {
            return Step::Notify(minutes_left(now, departure));
        }
        let wake = LEADS.iter().map(|l| alert - l).find(|w| *w > now + GRACE).unwrap_or(alert);
        Step::CheckAt(wake)
    }

    /// The trip wasn't in the stop's list; returns the step and the new miss count.
    pub fn when_missing(now: i64, minutes_before: i64, last_known: i64, misses: u32) -> (Step, u32) {
        let step = next(now, minutes_before, last_known, false);
        if last_known - now > LISTED_WITHIN {
            return (step, 0);
        }
        if now >= last_known - GONE_AFTER {
            return (Step::Left, misses + 1);
        }
        if matches!(step, Step::Notify(_)) {
            return (step, misses + 1);
        }
        let m = misses + 1;
        if m >= MAX_MISSES {
            return (Step::Lost, m);
        }
        let at = match step {
            Step::CheckAt(a) => a.min(now + RETRY),
            _ => now + RETRY,
        };
        (Step::CheckAt(at), m)
    }

    /// The refresh failed: keep going with the last known time, and try again soon when it's close.
    pub fn when_no_data(now: i64, minutes_before: i64, last_known: i64) -> Step {
        let step = next(now, minutes_before, last_known, false);
        match step {
            Step::CheckAt(a) if last_known - now <= LISTED_WITHIN => Step::CheckAt(a.min(now + RETRY)),
            s => s,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn steps() {
            let dep = 10_000;
            assert_eq!(next(dep - 40 * 60, 5, dep, false), Step::CheckAt(dep - 5 * 60 - 15 * 60));
            assert_eq!(next(dep - 5 * 60, 5, dep, false), Step::Notify(5));
            assert_eq!(next(dep + 61, 5, dep, false), Step::Left);
            assert_eq!(next(dep - 600, 5, dep, true), Step::Cancelled);
            assert_eq!(when_missing(dep - 600, 5, dep, 2).0, Step::Lost);
            assert_eq!(when_missing(dep - 3600, 5, dep, 2), (next(dep - 3600, 5, dep, false), 0));
        }
    }
}

use timing::Step;

// ---------------------------------------------------------------- bus alerts

/// One bus or tram to alert for at one stop, and how many minutes before it leaves.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BusAlertRequest {
    pub entity: String,
    pub stop: String,
    pub stop_name: String,
    pub line: String,
    pub line_label: String,
    pub direction: String,
    pub trip: String,
    pub destination: String,
    pub minutes_before: i64,
}

impl BusAlertRequest {
    pub fn id(&self) -> String {
        format!("{}_{}_{}_{}_{}", self.entity, self.line, self.direction, self.trip, self.stop)
    }
}

/// A set alert: the request, the departure's last known time, and when to look again.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BusAlert {
    pub request: BusAlertRequest,
    pub departure_sec: i64,
    pub live: bool,
    #[serde(default)]
    pub misses: u32,
    #[serde(default)]
    pub next_check: i64,
}

fn alerts_path() -> std::path::PathBuf {
    prefs::dir().join("bus_alerts.json")
}

/// Alerts that are over but couldn't be taken out of the file (a full phone): they don't notify again.
static OVER: std::sync::Mutex<std::collections::BTreeSet<String>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

/// When to look again at an alert for which that couldn't be saved: the time in the file has passed, and it would
/// be looked at (and asked for at De Lijn) every time.
static LATER: std::sync::Mutex<std::collections::BTreeMap<String, i64>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

pub fn all_alerts() -> Vec<BusAlert> {
    let (over, later) = (OVER.lock().unwrap().clone(), LATER.lock().unwrap().clone());
    let mut list = crate::intact::load::<Vec<BusAlert>>(&alerts_path());
    list.retain(|a| !over.contains(&a.request.id()));
    for a in &mut list {
        a.next_check = later.get(&a.request.id()).copied().unwrap_or(a.next_check);
    }
    list
}

/// False: the file is as it was.
fn save_alerts(list: &[BusAlert]) -> bool {
    if list.is_empty() {
        let gone = std::fs::remove_file(alerts_path()).is_ok() || !alerts_path().exists();
        if !guide_running() {
            apikey::forget_copies();
        }
        gone
    } else {
        serde_json::to_vec_pretty(list).is_ok_and(|j| prefs::write_private(&alerts_path(), &j))
    }
}

fn put_alert(a: BusAlert) -> bool {
    let id = a.request.id();
    let mut l = all_alerts();
    l.retain(|x| x.request.id() != id);
    let next = a.next_check;
    l.push(a);
    let saved = save_alerts(&l);
    if saved {
        OVER.lock().unwrap().remove(&id);
        LATER.lock().unwrap().clear();
    } else {
        LATER.lock().unwrap().insert(id, next);
    }
    saved
}

fn remove_alert(id: &str) -> bool {
    let mut l = all_alerts();
    l.retain(|x| x.request.id() != id);
    let saved = save_alerts(&l);
    if !saved {
        OVER.lock().unwrap().insert(id.into());
    }
    saved
}

pub fn find_alert(req: &BusAlertRequest) -> Option<BusAlert> {
    all_alerts().into_iter().find(|a| a.request.id() == req.id())
}

/// Sets (or replaces) the alert for `req`, with the departure's current time. False: it couldn't be saved, so
/// there is no (new) alert.
pub fn set_alert(req: BusAlertRequest, departure: i64, live: bool) -> bool {
    apikey::keep_copies();
    let id = req.id();
    let before = LATER.lock().unwrap().get(&id).copied();
    let alert = BusAlert { request: req, departure_sec: departure, live, misses: 0, next_check: 0 };
    let step = timing::next(time::now(), alert.request.minutes_before, departure, false);
    let saved = apply_step(alert, step);
    if !saved {
        // An earlier alert for this bus stays as it was.
        let mut later = LATER.lock().unwrap();
        match before {
            Some(at) => later.insert(id, at),
            None => later.remove(&id),
        };
    }
    changed();
    saved
}

/// False: it's off now, but comes back when LijnCtrl starts again.
pub fn cancel_alert(req: &BusAlertRequest) -> bool {
    let saved = remove_alert(&req.id());
    changed();
    saved
}

/// False: the alert should wait, but that couldn't be saved.
fn apply_step(alert: BusAlert, step: Step) -> bool {
    let req = alert.request.clone();
    let id = req.id();
    let nid = format!("bus:{id}");
    let title = f("{a0} to {a1}", &[("a0", &req.line_label), ("a1", &if req.destination.trim().is_empty() { req.direction.clone() } else { req.destination.clone() })]);
    match step {
        Step::CheckAt(at) => return put_alert(BusAlert { next_check: at, ..alert }),
        Step::Notify(minutes) => {
            remove_alert(&id);
            let text = if minutes <= 0 {
                f("{a0} is arriving at {a1} now.", &[("a0", &req.line_label), ("a1", &req.stop_name)])
            } else if alert.live {
                f("Leaves {a0} in {a1} min (live).", &[("a0", &req.stop_name), ("a1", &minutes)])
            } else {
                f("Leaves {a0} in {a1} min (timetable).", &[("a0", &req.stop_name), ("a1", &minutes)])
            };
            notify(&nid, &title, &text, gio::NotificationPriority::Urgent, "", false);
        }
        Step::Cancelled => {
            remove_alert(&id);
            notify(&nid, &title, &f("{a0} to {a1} is cancelled.", &[("a0", &req.line_label), ("a1", &req.destination)]), gio::NotificationPriority::Urgent, "", false);
        }
        Step::Left => {
            remove_alert(&id);
            notify(&nid, &title, &f("{a0} has left {a1}.", &[("a0", &req.line_label), ("a1", &req.stop_name)]), gio::NotificationPriority::Low, "", false);
        }
        Step::Lost => {
            remove_alert(&id);
            notify(&nid, &title, &f("Couldn't find {a0} at {a1} any more, so the alert stopped.", &[("a0", &req.line_label), ("a1", &req.stop_name)]), gio::NotificationPriority::Low, "", false);
        }
    }
    true
}

/// One look at an alert that's due: refresh its departure and decide.
async fn check_alert(alert: BusAlert) {
    let req = alert.request.clone();
    if apikey::current().is_none() {
        // Locked, and LijnCtrl was restarted since the alert was set: the last known time stands.
        apply_step(alert.clone(), timing::next(time::now(), req.minutes_before, alert.departure_sec, false));
        return;
    }
    let stop = StopKey::new(req.entity.clone(), req.stop.clone());
    let list = rt::run(async move { tokio::time::timeout(std::time::Duration::from_secs(15), crate::repo::upcoming(&stop, 30)).await.ok().and_then(|r| r.ok()) }).await;
    let now = time::now();
    let Some(list) = list else {
        apply_step(alert.clone(), timing::when_no_data(now, req.minutes_before, alert.departure_sec));
        return;
    };
    let line = LineKey::new(req.entity.clone(), req.line.clone());
    let d = list.iter().find(|d| d.line_key().as_ref() == Some(&line) && d.trip.as_deref() == Some(req.trip.as_str()) && d.direction.as_deref().is_none_or(|x| x == req.direction));
    match d {
        None => {
            let (step, misses) = timing::when_missing(now, req.minutes_before, alert.departure_sec, alert.misses);
            apply_step(BusAlert { misses, ..alert }, step);
        }
        Some(d) => {
            let fresh = BusAlert { departure_sec: d.time(), live: d.live, misses: 0, ..alert };
            apply_step(fresh, timing::next(now, req.minutes_before, d.time(), d.cancelled));
        }
    }
}

/// Every 15 seconds: leave reminders that are due show, and bus alerts that are due get their look
/// (one at a time).
fn tick() {
    check_leave();
    if CHECKING.with(|c| c.get()) {
        return;
    }
    let now = time::now();
    let due: Vec<BusAlert> = all_alerts().into_iter().filter(|a| a.next_check <= now).collect();
    if due.is_empty() {
        return;
    }
    CHECKING.with(|c| c.set(true));
    rt::spawn_local(async move {
        for a in due {
            check_alert(a).await;
        }
        CHECKING.with(|c| c.set(false));
        changed();
    });
}

// ---------------------------------------------------------------- leave reminders

fn leave_id(to_work: bool) -> &'static str {
    if to_work { "leave:work" } else { "leave:home" }
}

/// "Forgot PIN?": takes back every notification (they name your stops), and NtfyCtrl stops waking LijnCtrl.
pub fn forget() {
    if let Some(app) = app() {
        for id in ["leave:work", "leave:home", "guide"] {
            crate::ntfyctrl::withdraw_now(&app, id);
        }
    }
    crate::ntfyctrl::unregister();
}

/// Shows the leave reminders that are due (each once), and takes away one that is an hour old: it is
/// of no use any more.
fn check_leave() {
    let Some(app) = app() else { return };
    let now = time::now();
    let old: Vec<bool> = LEAVE_SHOWN.with(|s| {
        let mut s = s.borrow_mut();
        let old = s.iter().filter(|(_, at)| now - at >= 3600).map(|(w, _)| *w).collect();
        s.retain(|(_, at)| now - at < 3600);
        old
    });
    for to_work in old {
        crate::ntfyctrl::withdraw(&app, leave_id(to_work));
    }
    if saved::state() != saved::State::Ready {
        return;
    }
    for (to_work, at) in saved::read(|d| leave::due(d, now)).unwrap_or_default() {
        // Written down first, so it never comes twice.
        saved::update(|d| d.reminded.set(to_work, at));
        // Kept running until it's shown: this process may have been started only for it.
        let hold = app.hold();
        rt::spawn_local(async move {
            let _hold = hold;
            remind(to_work).await;
        });
    }
}

/// NtfyCtrl runs checks that are close together in one go, so it can wake LijnCtrl up to a minute
/// before a reminder's time, and then only comes back the next day: stay until it has been shown.
fn wait_for_leave() {
    let now = time::now();
    let Some(at) = saved::read(|d| leave::soon(d, now)).flatten() else { return };
    let Some(app) = app() else { return };
    let hold = app.hold();
    rt::spawn_local(async move {
        let _hold = hold;
        // In short steps: the phone may sleep, or its clock may be set, in between.
        while (1..=leave::EARLY_S).contains(&(at - time::now())) {
            gtk::glib::timeout_future_seconds((at - time::now()).clamp(1, 10) as u32).await;
        }
        check_leave();
        // The other one may be close behind.
        wait_for_leave();
    });
}

async fn remind(to_work: bool) {
    let d = saved::get();
    let (Some(home), Some(work)) = (d.home, d.work) else { return };
    let (from, to) = if to_work { (home, work) } else { (work, home) };
    // The first departure, when the route planner is on and answers in time; the reminder never
    // waits long for it.
    let ride = if prefs::load().use_transitous {
        rt::run(async move {
            let plan = transitous::plan(from.to_point(), to.to_point(), time::now(), false, true);
            tokio::time::timeout(std::time::Duration::from_secs(8), plan).await.ok().and_then(|r| r.ok())
        })
        .await
        .and_then(|l| first_ride(&l, time::now()))
    } else {
        None
    };
    let title = if to_work { t("Time to leave for work") } else { t("Time to go home") };
    let open = if to_work { "between/WORK" } else { "between/HOME" };
    notify(leave_id(to_work), title, &leave_text(ride.as_ref(), time::now()), gio::NotificationPriority::Urgent, open, false);
    LEAVE_SHOWN.with(|s| {
        let mut s = s.borrow_mut();
        s.retain(|(w, _)| *w != to_work);
        s.push((to_work, time::now()));
    });
}

/// The first ride to take: of the journey whose first ride leaves soonest, not counting those that
/// have left or are cancelled.
fn first_ride(journeys: &[Journey], now: i64) -> Option<JourneyLeg> {
    journeys.iter().filter_map(|j| j.legs.iter().find(|l| !l.is_walk())).filter(|l| !l.cancelled && l.start >= now).min_by_key(|l| l.start).cloned()
}

fn leave_text(ride: Option<&JourneyLeg>, now: i64) -> String {
    let Some(r) = ride else { return t("Tap to see the next departures.").into() };
    let minutes = timing::minutes_left(now, r.start);
    let clock = time::clock(r.start);
    match [&r.badge, &r.headsign].into_iter().flatten().find(|s| !s.trim().is_empty()) {
        Some(name) => f("{a0} leaves {a1} at {a2}, in {a3} min.", &[("a0", name), ("a1", &r.from_name), ("a2", &clock), ("a3", &minutes)]),
        None => f("First departure from {a0} at {a1}, in {a2} min.", &[("a0", &r.from_name), ("a1", &clock), ("a2", &minutes)]),
    }
}

fn leave_reminders() -> Vec<leave::LeaveReminder> {
    if saved::state() != saved::State::Ready {
        return vec![];
    }
    saved::read(leave::active).unwrap_or_default()
}

// ---------------------------------------------------------------- disruption alerts

fn stop_source(stop: &str) -> String {
    format!("s:{stop}:")
}
fn line_source(line: &str) -> String {
    format!("l:{line}:")
}

/// A stable short hash of a disruption's text (Kotlin's String.hashCode()).
fn hash_code(s: &str) -> i32 {
    s.encode_utf16().fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(c as i32))
}

/// What to remember after a look: everything found, plus what was already remembered for the stops
/// and lines whose request failed this time. None when nothing worked at all.
fn next_seen(previous: &[String], found: &HashSet<String>, failed: &HashSet<String>, any_ok: bool) -> Option<Vec<String>> {
    if !any_ok {
        return None;
    }
    let mut out: Vec<String> = found.iter().cloned().collect();
    out.extend(previous.iter().filter(|id| failed.iter().any(|f| id.starts_with(f.as_str()))).cloned());
    out.sort();
    out.dedup();
    Some(out)
}

/// Looks once. The first look after turning alerts on only remembers what's already going on.
pub fn check_disruptions(quiet: bool) {
    check_disruptions_for(quiet, None);
}

/// NtfyCtrl's timer woke LijnCtrl (without a window when it wasn't running) for the half-hourly
/// disruption check; the app is let go again when the check is done.
pub fn on_wake(trigger: crate::ntfyctrl::Trigger, work: crate::ntfyctrl::Work) {
    match trigger {
        // The reminders keep the process running themselves until they are shown.
        crate::ntfyctrl::Trigger::CheckKind(k) if k.starts_with("leave-") => {
            check_leave();
            wait_for_leave();
            work.finish();
        }
        crate::ntfyctrl::Trigger::Check | crate::ntfyctrl::Trigger::CheckKind(_) if prefs::load().disruption_alerts => check_disruptions_for(false, Some(work)),
        _ => work.finish(),
    }
}

/// `work`: what keeps a process that was started only for this check alive; dropped (on every way
/// out) when the check is over.
fn check_disruptions_for(quiet: bool, work: Option<crate::ntfyctrl::Work>) {
    let Some(key) = apikey::get(apikey::Which::Api) else { return };
    if saved::state() != saved::State::Ready {
        return;
    }
    let language = prefs::load().message_language_key().to_string();
    let data = saved::get();
    rt::spawn_local(async move {
        let _work = work;
        let stops = data.stops.clone();
        let lines = data.lines.clone();
        let (found, failed, any_ok) = rt::run(async move {
            let _ = key;
            let mut found: Vec<(String, (String, String))> = vec![];
            let mut failed = HashSet::new();
            let mut any_ok = false;
            for s in &stops {
                let source = stop_source(&s.key().to_string());
                let mut list = vec![];
                for r in [delijn::stop_disruptions(&s.key()).await, delijn::stop_diversions(&s.key()).await] {
                    match r {
                        Ok(l) => {
                            any_ok = true;
                            list.extend(l);
                        }
                        Err(_) => {
                            failed.insert(source.clone());
                        }
                    }
                }
                for d in list {
                    let l = departures::localized(&d, &language);
                    let id = format!("{source}{}", hash_code(&(l.title.clone() + &l.text)));
                    if !found.iter().any(|(x, _)| *x == id) {
                        let text = [l.title, l.text].into_iter().filter(|x| !x.trim().is_empty()).collect::<Vec<_>>().join("\n");
                        found.push((id, (s.title(), text)));
                    }
                }
            }
            for sl in &lines {
                let key = sl.key();
                let source = line_source(&key.to_string());
                let dirs = match delijn::line_directions(&key).await {
                    Ok(d) => {
                        any_ok = true;
                        d
                    }
                    Err(_) => {
                        failed.insert(source.clone());
                        vec![]
                    }
                };
                let mut names: Vec<String> = dirs.into_iter().filter_map(|d| d.direction).collect();
                names.dedup();
                for dir in names {
                    match delijn::line_disruptions(&key, &dir).await {
                        Ok(list) => {
                            any_ok = true;
                            for d in list {
                                let l = departures::localized(&d, &language);
                                let id = format!("{source}{}", hash_code(&(l.title.clone() + &l.text)));
                                if !found.iter().any(|(x, _)| *x == id) {
                                    let text = [l.title, l.text].into_iter().filter(|x| !x.trim().is_empty()).collect::<Vec<_>>().join("\n");
                                    found.push((id, (f("Line {a0}", &[("a0", &sl.public_number)]), text)));
                                }
                            }
                        }
                        Err(_) => {
                            failed.insert(source.clone());
                        }
                    }
                }
            }
            (found, failed, any_ok)
        })
        .await;
        let seen = saved::get().seen;
        let ids: HashSet<String> = found.iter().map(|(i, _)| i.clone()).collect();
        let Some(next) = next_seen(&seen, &ids, &failed, any_ok || (data.stops.is_empty() && data.lines.is_empty())) else { return };
        let new: Vec<_> = found.into_iter().filter(|(i, _)| !seen.contains(i)).collect();
        if next != seen {
            saved::update(|d| d.seen = next);
        }
        if quiet {
            return;
        }
        for (id, (place, text)) in new.into_iter().take(5) {
            notify(&format!("disruption:{id}"), &f("Disruption: {a0}", &[("a0", &place)]), &text, gio::NotificationPriority::Normal, "", false);
        }
    });
}

// ---------------------------------------------------------------- trip guidance

/// One part of a guided journey.
#[derive(Clone, Debug)]
struct GuideLeg {
    walk: bool,
    mode: LegMode,
    from_name: String,
    to_name: String,
    start: i64,
    end: i64,
    scheduled_start: Option<i64>,
    badge: Option<String>,
    headsign: Option<String>,
    line: Option<LineKey>,
    trip: Option<String>,
    from: Option<StopKey>,
    to: Option<StopKey>,
    to_point: Option<(f64, f64)>,
    track: Option<String>,
}

struct Guide {
    legs: Vec<GuideLeg>,
    dep_live: RefCell<HashMap<usize, i64>>,
    arr_live: RefCell<HashMap<usize, i64>>,
    matched: RefCell<HashMap<usize, Departure>>,
    fired: RefCell<HashSet<String>>,
    started: i64,
    stopped: Cell<bool>,
}

struct Moment {
    id: String,
    at: i64,
    title: String,
    text: String,
}

const GUIDE_MAX_S: i64 = 4 * 60 * 60;
/// The vehicle counts as nearly at your stop within this distance.
const NEAR_M: f64 = 450.0;

pub fn guide_running() -> bool {
    GUIDE.with(|g| g.borrow().as_ref().is_some_and(|g| !g.stopped.get()))
}

/// Starts trip guidance for `j`: one notification that says what's next, with alerts.
pub fn start_guide(j: &Journey) {
    stop_guide_quiet();
    if apikey::current().is_none() {
        return;
    }
    apikey::keep_copies();
    let legs = j
        .legs
        .iter()
        .map(|l| GuideLeg {
            walk: l.is_walk(),
            mode: l.mode,
            from_name: l.from_name.clone(),
            to_name: l.to_name.clone(),
            start: l.start,
            end: l.end,
            scheduled_start: l.scheduled_start,
            badge: l.badge.clone(),
            headsign: l.headsign.clone(),
            line: l.line.clone(),
            trip: l.trip.clone(),
            from: l.from_stop.clone(),
            to: l.to_stop.clone(),
            to_point: l.path.last().map(|p| (p.lat, p.lon)),
            track: l.track.clone(),
        })
        .collect::<Vec<_>>();
    let destination = legs.last().map(|l| l.to_name.clone()).unwrap_or_default();
    let g = Rc::new(Guide {
        legs,
        dep_live: RefCell::new(HashMap::new()),
        arr_live: RefCell::new(HashMap::new()),
        matched: RefCell::new(HashMap::new()),
        fired: RefCell::new(HashSet::new()),
        started: time::now(),
        stopped: Cell::new(false),
    });
    GUIDE.with(|x| x.replace(Some(g.clone())));
    notify("guide", &f("Trip to {a0}", &[("a0", &destination)]), t("Getting live times…"), gio::NotificationPriority::Normal, "", true);
    changed();
    rt::spawn_local(async move { run_guide(g).await });
}

fn stop_guide_quiet() {
    if let Some(g) = GUIDE.with(|x| x.borrow_mut().take()) {
        g.stopped.set(true);
    }
    if let Some(app) = app() {
        crate::ntfyctrl::withdraw(&app, "guide");
    }
}

/// Stops trip guidance (the notification's Stop button, or the route page).
pub fn stop_guide() {
    stop_guide_quiet();
    if all_alerts().is_empty() {
        apikey::forget_copies();
    }
    changed();
}

fn finish_guide(destination: &str, text: &str) {
    stop_guide_quiet();
    notify("guide-done", &f("Trip to {a0}", &[("a0", &destination)]), text, gio::NotificationPriority::Normal, "", false);
    if all_alerts().is_empty() {
        apikey::forget_copies();
    }
    changed();
}

fn ride_noun(mode: LegMode, badge: &str) -> String {
    match mode {
        LegMode::Tram => f("Tram {a0}", &[("a0", &badge)]),
        LegMode::Train => f("Train {a0}", &[("a0", &badge)]),
        LegMode::Metro => f("Metro {a0}", &[("a0", &badge)]),
        _ => f("Bus {a0}", &[("a0", &badge)]),
    }
}

fn moments(g: &Guide) -> Vec<Moment> {
    let dep = g.dep_live.borrow();
    let arr = g.arr_live.borrow();
    let mut out = vec![];
    let Some(first_ride) = g.legs.iter().position(|l| !l.walk) else { return out };
    let first = &g.legs[first_ride];
    let dep0 = dep.get(&first_ride).copied().unwrap_or(first.start);
    let walk_before: i64 = g.legs[..first_ride].iter().map(|l| l.end - l.start).sum();
    if walk_before > 0 {
        out.push(Moment {
            id: "leave".into(),
            at: dep0 - walk_before - 60,
            title: t("Time to leave").into(),
            text: f("Leave now to walk to {a0} ({a1} min).", &[("a0", &first.from_name), ("a1", &(walk_before / 60))]),
        });
    }
    for (i, l) in g.legs.iter().enumerate() {
        if l.walk {
            continue;
        }
        let what = l.badge.as_deref().map(|b| ride_noun(l.mode, b)).unwrap_or_else(|| t("Your ride").into());
        let d = dep.get(&i).copied().unwrap_or(l.start);
        let a = arr.get(&i).copied().unwrap_or(l.end);
        let toward = l.headsign.as_deref().map(|h| format!(" {}", f("to {a0}", &[("a0", &h)]))).unwrap_or_default();
        let platform = l.track.as_deref().map(|tr| format!(" · {}", f("Platform {a0}", &[("a0", &tr)]))).unwrap_or_default();
        out.push(Moment {
            id: format!("board-{i}"),
            at: d - 120,
            title: f("{a0} is coming", &[("a0", &format!("{what}{toward}"))]),
            text: f("{a0} arrives at {a1} in about 2 minutes.", &[("a0", &what), ("a1", &l.from_name)]) + &platform,
        });
        out.push(Moment {
            id: format!("alight-{i}"),
            at: a - 120,
            title: f("Get off at {a0}", &[("a0", &l.to_name)]),
            text: f("Get ready: you get off at {a0} in about 2 minutes.", &[("a0", &l.to_name)]),
        });
    }
    out.sort_by_key(|m| m.at);
    out
}

/// The departure that is this ride: the same trip when known, else the same line number around the planned time.
fn same_ride(d: &Departure, l: &GuideLeg, planned: i64) -> bool {
    if let (Some(trip), Some(line)) = (&l.trip, &l.line) {
        return d.trip.as_deref() == Some(trip.as_str()) && d.line.as_deref() == Some(line.line.as_str());
    }
    let number = d.line_key().map(|k| crate::data::lines::get(&k).map(|i| i.public_number).unwrap_or(k.line));
    match (number, &l.badge) {
        (Some(n), Some(b)) => n.eq_ignore_ascii_case(b) && (d.scheduled - planned).abs() <= 180,
        _ => false,
    }
}

async fn refresh_ride(g: &Guide, i: usize) {
    let l = g.legs[i].clone();
    let Some(from) = l.from.clone() else { return };
    let planned = l.scheduled_start.unwrap_or(l.start);
    let now = time::now();
    if g.dep_live.borrow().get(&i).copied().unwrap_or(l.start) > now - 120 {
        let f2 = from.clone();
        let list = rt::run(async move {
            let list = crate::repo::upcoming(&f2, 30).await.unwrap_or_default();
            crate::data::lines::ensure(list.iter().filter_map(|d| d.line_key()).collect()).await;
            list
        })
        .await;
        if let Some(d) = list.iter().find(|d| same_ride(d, &l, planned)) {
            g.matched.borrow_mut().insert(i, d.clone());
            g.dep_live.borrow_mut().insert(i, d.time());
        }
    }
    let m = g.matched.borrow().get(&i).cloned();
    if let (Some(m), Some(to)) = (m, l.to.clone()) {
        let list = rt::run(async move { crate::repo::upcoming(&to, 30).await.unwrap_or_default() }).await;
        match list.iter().find(|d| d.line == m.line && d.trip == m.trip) {
            Some(d) => {
                g.arr_live.borrow_mut().insert(i, d.time());
            }
            None => {
                let delay = g.dep_live.borrow().get(&i).copied().unwrap_or(l.start) - l.start;
                g.arr_live.borrow_mut().insert(i, l.end + delay);
            }
        }
    }
}

async fn run_guide(g: Rc<Guide>) {
    // The text the notification has now: sent again only when it changes.
    let mut said = String::new();
    let destination = g.legs.last().map(|l| l.to_name.clone()).unwrap_or_default();
    let rides: Vec<usize> = g.legs.iter().enumerate().filter(|(_, l)| !l.walk).map(|(i, _)| i).collect();
    while !g.stopped.get() && time::now() - g.started < GUIDE_MAX_S {
        let now = time::now();
        let current = rides.iter().copied().find(|i| g.arr_live.borrow().get(i).copied().unwrap_or(g.legs[*i].end) > now - 60);
        if current.is_none() {
            let last_end = g.legs.last().map(|l| l.end).unwrap_or(now);
            if now > last_end - 60 || rides.is_empty() {
                finish_guide(&destination, &f("You've arrived at {a0}. Trip guidance stopped.", &[("a0", &destination)]));
                return;
            }
        }
        if let Some(i) = current {
            refresh_ride(&g, i).await;
            if g.stopped.get() {
                return;
            }
        }
        let ms = moments(&g);
        // "Get off soon" a little early when the vehicle itself is seen close to your stop.
        if let Some(i) = current {
            let l = g.legs[i].clone();
            let dep = g.dep_live.borrow().get(&i).copied().unwrap_or(l.start);
            let id = format!("alight-{i}");
            if gtfs::has_key() && now > dep && !g.fired.borrow().contains(&id) {
                if let (Some((lat, lon)), Some(to)) = (l.to_point, l.to.clone()) {
                    let arr = g.arr_live.borrow().get(&i).copied().unwrap_or(l.end);
                    let trip = g.matched.borrow().get(&i).and_then(|m| m.trip.clone()).or(l.trip.clone());
                    let target = LiveTarget { stops: HashMap::from([(to.number.clone(), arr)]), trip_number: trip };
                    let fix = rt::run(async move { gtfs::locate(vec![target]).await.ok().and_then(|v| v.into_iter().next().flatten()) }).await;
                    if let Some(fx) = fix {
                        if distance_metres(fx.lat, fx.lon, lat, lon) < NEAR_M {
                            g.fired.borrow_mut().insert(id);
                            notify("guide-alert", &f("Get off at {a0}", &[("a0", &l.to_name)]), &f("Your stop is next: get off at {a0}.", &[("a0", &l.to_name)]), gio::NotificationPriority::Urgent, "", false);
                        }
                    }
                }
            }
        }
        if g.stopped.get() {
            return;
        }
        let now = time::now();
        for m in ms.iter().filter(|m| m.at <= now) {
            if g.fired.borrow_mut().insert(m.id.clone()) && m.at > now - 180 {
                notify("guide-alert", &m.title, &m.text, gio::NotificationPriority::Urgent, "", false);
            }
        }
        let next = ms.iter().find(|m| m.at > now && !g.fired.borrow().contains(&m.id));
        let status = match next {
            Some(m) => f("Next: {a0}, in {a1} min", &[("a0", &m.title), ("a1", &((m.at - now + 59).div_euclid(60)))]),
            None => f("Almost at {a0}", &[("a0", &destination)]),
        };
        if said != status {
            notify("guide", &f("Trip to {a0}", &[("a0", &destination)]), &status, gio::NotificationPriority::Normal, "", true);
            said = status;
        }
        let soon = next.is_some_and(|m| m.at - now < 240);
        glib::timeout_future_seconds(if soon { 15 } else { 30 }).await;
    }
    if !g.stopped.get() {
        finish_guide(&destination, t("Stopped watching after three hours."));
    }
}

// ---------------------------------------------------------------- staying alive

/// Whether LijnCtrl keeps running with the window closed: a bus alert is set, guidance runs, or
/// disruption alerts or a leave reminder are on.
pub fn keeps_running() -> bool {
    let p = prefs::load();
    if saved::state() == saved::State::Silent {
        // Not known yet: it stays until it is.
        return p.run_in_background;
    }
    p.run_in_background && (!all_alerts().is_empty() || guide_running() || ((p.disruption_alerts || !leave_reminders().is_empty()) && !crate::ntfyctrl::in_use()))
}

/// NtfyCtrl's shared timer does the half-hourly disruption check (it is installed and switched on),
/// so LijnCtrl doesn't stay running for it.
pub fn via_ntfyctrl() -> bool {
    crate::ntfyctrl::in_use()
}

/// What LijnCtrl hands to NtfyCtrl: the disruption check every 30 minutes, a daily wake-up at the
/// time of each leave reminder (on other days than the chosen ones nothing is shown); and that it
/// still has to run itself (started at login) while a bus alert waits.
fn registration(p: &prefs::Prefs, alerts_waiting: bool, reminders: &[leave::LeaveReminder]) -> crate::ntfyctrl::Registration {
    let now = time::now();
    let daily = reminders.iter().filter_map(|r| {
        // Belgian time, as the phone's own clock shows it.
        let at = glib::DateTime::from_unix_local(r.next(now)?).ok()?;
        Some(crate::ntfyctrl::Extra {
            kind: if r.to_work { "leave-work" } else { "leave-home" }.into(),
            every_min: 0,
            first_after_s: 60,
            daily_at_min: Some((at.hour() * 60 + at.minute()) as u32),
        })
    });
    crate::ntfyctrl::Registration {
        name: "LijnCtrl",
        enabled: p.run_in_background && (p.disruption_alerts || alerts_waiting || !reminders.is_empty()),
        topics: vec![],
        check_every_min: if p.disruption_alerts { 30 } else { 0 },
        first_check_after_s: 60,
        push_min_gap_s: 0,
        extra_checks: daily.collect(),
        resident: alerts_waiting,
        background_args: vec!["--background".into()],
        categories: vec![],
        settings_action: "app.open::settings".into(),
    }
}

/// Holds the app while it has work, starts it at login while alerts wait, and runs the half-hourly
/// disruption check.
pub fn apply() {
    let Some(app) = app() else { return };
    if saved::state() == saved::State::Silent {
        // Not known yet which reminders there are: nothing is taken away. Asked for again when it is.
        HELD.with(|h| {
            h.borrow_mut().get_or_insert_with(|| app.hold());
        });
        return;
    }
    let p = prefs::load();
    let keep = keeps_running();
    HELD.with(|h| {
        let mut h = h.borrow_mut();
        if keep && h.is_none() {
            *h = Some(app.hold());
        } else if !keep {
            *h = None;
        }
    });
    let handed_over = crate::ntfyctrl::in_use();
    let waiting = !all_alerts().is_empty();
    let reminders = leave_reminders();
    let work = p.disruption_alerts || waiting || !reminders.is_empty();
    if handed_over && p.run_in_background && work {
        crate::ntfyctrl::register(&registration(&p, waiting, &reminders));
    } else {
        crate::ntfyctrl::unregister();
    }
    let timer_on = DISRUPTION_TIMER.with(|t| t.borrow().is_some());
    // The check's own half-hourly timer runs only while LijnCtrl does the checking itself.
    let want_timer = p.disruption_alerts && !handed_over;
    if want_timer && !timer_on {
        let id = glib::timeout_add_seconds_local(30 * 60, || {
            check_disruptions(false);
            glib::ControlFlow::Continue
        });
        DISRUPTION_TIMER.with(|t| t.replace(Some(id)));
    } else if !want_timer && timer_on {
        if let Some(id) = DISRUPTION_TIMER.with(|t| t.borrow_mut().take()) {
            id.remove();
        }
    }
    // With NtfyCtrl, it starts LijnCtrl at login when a bus alert waits; no entry of our own.
    set_autostart(!handed_over && p.run_in_background && work);
}

fn set_autostart(on: bool) {
    let dir = glib::user_config_dir().join("autostart");
    // A test instance (LIJNCTRL_TEST) has its own entry, never the installed app's.
    let file = dir.join(format!("{}.Background.desktop", crate::app_id()));
    if !on {
        let _ = std::fs::remove_file(file);
        return;
    }
    let exe = installed_exe();
    #[cfg(feature = "testhooks")]
    let test = if crate::app_id().ends_with(".Test") { "env LIJNCTRL_TEST=1 " } else { "" };
    #[cfg(not(feature = "testhooks"))]
    let test = "";
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(file, format!("[Desktop Entry]\nType=Application\nName=LijnCtrl (alerts)\nComment=Bus and disruption alerts, leave reminders\nExec={test}{exe} --background\nIcon=com.vknxworks.LijnCtrl\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n"));
}

/// Called once at start-up.
pub fn start(app: &adw::Application) {
    APP.with(|a| a.replace(Some(app.clone())));
    let stop = gio::SimpleAction::new("guide-stop", None);
    stop.connect_activate(|_, _| stop_guide());
    app.add_action(&stop);
    glib::timeout_add_seconds_local(15, || {
        tick();
        glib::ControlFlow::Continue
    });
    apply();
    tick();
    if prefs::load().disruption_alerts && !lock::enabled() && !crate::ntfyctrl::service_mode() {
        glib::timeout_add_seconds_local_once(20, || check_disruptions(false));
    }
}

/// The path to start this app by (autostart entries, NtfyCtrl): the running binary's, without the
/// " (deleted)" Linux adds to /proc/self/exe while an update replaces the file; if that file is gone,
/// the installed one in ~/.local/bin, or just the program's name.
pub fn installed_exe() -> String {
    let exe = std::env::current_exe().ok().map(|p| p.display().to_string()).unwrap_or_default();
    let exe = exe.strip_suffix(" (deleted)").unwrap_or(&exe).to_string();
    let name = std::path::Path::new(&exe).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let local = gtk::glib::home_dir().join(".local/bin").join(&name);
    if !exe.is_empty() && std::path::Path::new(&exe).is_file() {
        exe
    } else if !name.is_empty() && local.is_file() {
        local.display().to_string()
    } else {
        name
    }
}

#[cfg(test)]
mod handover_tests {
    use super::*;

    /// What NtfyCtrl is asked to do for each combination of the two switches and a waiting bus alert.
    #[test]
    fn registration_follows_the_switches() {
        let mut p = prefs::Prefs::default();
        p.run_in_background = true;
        p.disruption_alerts = true;
        let r = registration(&p, false, &[]);
        assert!(r.enabled && !r.resident);
        assert_eq!((r.check_every_min, r.topics.len()), (30, 0));
        // A bus alert waits: LijnCtrl itself has to run (started at login by NtfyCtrl).
        let r = registration(&p, true, &[]);
        assert!(r.enabled && r.resident);
        assert_eq!(r.background_args, ["--background"]);
        // Disruption alerts off: no timer, only the start at login for the bus alert.
        p.disruption_alerts = false;
        let r = registration(&p, true, &[]);
        assert!(r.enabled && r.resident);
        assert_eq!(r.check_every_min, 0);
        assert!(!registration(&p, false, &[]).enabled);
        // "Run in the background" off: nothing at all.
        p.disruption_alerts = true;
        p.run_in_background = false;
        assert!(!registration(&p, true, &[]).enabled);
    }

    /// A leave reminder is a wake-up of its own, once a day; LijnCtrl doesn't stay running for it.
    #[test]
    fn a_reminder_is_a_daily_wake_up() {
        let mut p = prefs::Prefs::default();
        p.run_in_background = true;
        p.disruption_alerts = false;
        let morning = leave::LeaveReminder { enabled: true, ..leave::LeaveReminder::new(true) };
        let r = registration(&p, false, &[morning.clone(), leave::LeaveReminder { to_work: false, ..morning.clone() }]);
        assert!(r.enabled && !r.resident && r.check_every_min == 0);
        let kinds: Vec<_> = r.extra_checks.iter().map(|x| (x.kind.as_str(), x.every_min, x.daily_at_min.is_some_and(|m| m < 1440))).collect();
        assert_eq!(kinds, [("leave-work", 0, true), ("leave-home", 0, true)]);
        p.run_in_background = false;
        assert!(!registration(&p, false, &[morning]).enabled);
    }

    #[test]
    fn a_reminder_names_the_first_ride() {
        let now = 1_797_000_000;
        let leg = |mode, start: i64, badge: Option<&str>| {
            let mut l = JourneyLeg::blank(mode, "Korenmarkt", "Station", start, start + 600);
            l.badge = badge.map(Into::into);
            l
        };
        let j = |legs| Journey { legs, source: String::new() };
        let gone = j(vec![leg(LegMode::Bus, now - 60, Some("1"))]);
        let later = j(vec![leg(LegMode::Walk, now, None), leg(LegMode::Bus, now + 900, Some("5"))]);
        let soon = j(vec![leg(LegMode::Walk, now, None), leg(LegMode::Tram, now + 300, Some("4"))]);
        let mut off = leg(LegMode::Bus, now + 60, Some("9"));
        off.cancelled = true;
        let r = first_ride(&[gone, later, j(vec![off]), soon], now).unwrap();
        assert_eq!(r.badge.as_deref(), Some("4"));
        assert!(leave_text(Some(&r), now).contains(&time::clock(now + 300)));
        assert!(first_ride(&[j(vec![leg(LegMode::Walk, now, None)])], now).is_none());
    }
}
