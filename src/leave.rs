// SPDX-License-Identifier: GPL-3.0-only
//! "Time to leave" reminders for the route between Home and Work (LeaveReminder.kt): one for each
//! way, on the days and at the time you chose. This file holds the model and the timing; alerts.rs
//! shows them. Kept only on this phone, in the encrypted saved file.

use serde::{Deserialize, Serialize};

use crate::data::saved::SavedData;
use crate::time;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", from = "Written")]
pub struct LeaveReminder {
    /// Home → Work when true, Work → Home otherwise.
    pub to_work: bool,
    pub enabled: bool,
    /// Minutes after midnight, Belgian time.
    pub minute_of_day: i64,
    /// Days of the week it goes off: 1 = Monday … 7 = Sunday, sorted.
    pub days: Vec<u32>,
}

/// As it stands in a file: what is missing gets the direction's own default.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Written {
    to_work: bool,
    #[serde(default)]
    enabled: bool,
    minute_of_day: Option<i64>,
    days: Option<Vec<u32>>,
}

impl From<Written> for LeaveReminder {
    fn from(w: Written) -> Self {
        let d = Self::new(w.to_work);
        let mut days = w.days.unwrap_or(d.days);
        days.sort();
        days.dedup();
        Self { to_work: w.to_work, enabled: w.enabled, minute_of_day: w.minute_of_day.unwrap_or(d.minute_of_day), days }
    }
}

impl LeaveReminder {
    /// A new one, off: working days at 07:30 to work, at 17:00 back home.
    pub fn new(to_work: bool) -> Self {
        Self { to_work, enabled: false, minute_of_day: if to_work { 7 * 60 + 30 } else { 17 * 60 }, days: vec![1, 2, 3, 4, 5] }
    }
    pub fn is_plausible(&self) -> bool {
        (0..1440).contains(&self.minute_of_day) && self.days.iter().all(|d| (1..=7).contains(d))
    }
    /// On, and with at least one day to go off on.
    pub fn active(&self) -> bool {
        self.enabled && !self.days.is_empty() && self.is_plausible()
    }
    pub fn hour_minute(&self) -> (u32, u32) {
        let m = self.minute_of_day.clamp(0, 1439) as u32;
        (m / 60, m % 60)
    }
    /// "07:30", as the app shows every time.
    pub fn clock(&self) -> String {
        let (h, m) = self.hour_minute();
        format!("{h:02}:{m:02}")
    }
    /// When it is due on `day`, whichever day that is. On the night the clocks go forward, a time in
    /// the skipped hour moves to just after it.
    fn on(&self, day: time::Date) -> i64 {
        let (h, m) = self.hour_minute();
        let at = time::at(day, h, m);
        if time::local(at).hour == h { at } else { at + 3600 }
    }
    fn goes_off_on(&self, day: time::Date) -> bool {
        self.days.contains(&(day.weekday() + 1))
    }
    /// The first time after `now` that it's due; None when it's off or has no days.
    pub fn next(&self, now: i64) -> Option<i64> {
        if !self.active() {
            return None;
        }
        let today = time::local(now).date;
        (0..=7).map(|n| today.plus(n)).filter(|d| self.goes_off_on(*d)).map(|d| self.on(d)).find(|at| *at > now)
    }
    /// The last time at or before `now` that it was due (today or yesterday).
    fn last(&self, now: i64) -> Option<i64> {
        if !self.active() {
            return None;
        }
        let today = time::local(now).date;
        [0, -1].into_iter().map(|n| today.plus(n)).filter(|d| self.goes_off_on(*d)).map(|d| self.on(d)).find(|at| *at <= now)
    }
}

/// The reminder for one direction, or a new one (off) when none was saved yet.
pub fn for_direction(list: &[LeaveReminder], to_work: bool) -> LeaveReminder {
    list.iter().find(|r| r.to_work == to_work).cloned().unwrap_or_else(|| LeaveReminder::new(to_work))
}

/// The list with `r` in place of the one for the same direction.
pub fn with(list: &[LeaveReminder], r: LeaveReminder) -> Vec<LeaveReminder> {
    let mut out: Vec<LeaveReminder> = list.iter().filter(|x| x.to_work != r.to_work).cloned().collect();
    out.push(r);
    out.sort_by_key(|r| !r.to_work);
    out
}

/// A reminder that comes this late (the phone was off or asleep) or later is skipped.
const TOO_LATE_S: i64 = 65 * 60;

/// Up to when each reminder has been dealt with (shown, or too late): one never comes twice, and one
/// that was due while LijnCtrl wasn't running still comes when it isn't too late.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Handled {
    pub work: i64,
    pub home: i64,
}

impl Handled {
    fn until(&self, to_work: bool, now: i64) -> i64 {
        let at = if to_work { self.work } else { self.home };
        // Written while the clock ran ahead: it says nothing about now.
        if at > now + 120 { 0 } else { at }
    }
    pub fn set(&mut self, to_work: bool, at: i64) {
        if to_work {
            self.work = at;
        } else {
            self.home = at;
        }
    }
}

/// Whether the reminder can go off at all: on, with days, and both places saved.
fn usable(d: &SavedData, r: &LeaveReminder) -> bool {
    r.active() && d.home.is_some() && d.work.is_some()
}

/// The reminders that can go off.
pub fn active(d: &SavedData) -> Vec<LeaveReminder> {
    [true, false].into_iter().map(|w| for_direction(&d.reminders, w)).filter(|r| usable(d, r)).collect()
}

/// The reminders to show now: (to work, when it was due).
pub fn due(d: &SavedData, now: i64) -> Vec<(bool, i64)> {
    active(d).into_iter().filter_map(|r| r.last(now).map(|at| (r.to_work, at))).filter(|(w, at)| now - at < TOO_LATE_S && *at > d.reminded.until(*w, now)).collect()
}

/// How long before its time LijnCtrl waits for a reminder when it's woken for one.
pub const EARLY_S: i64 = 150;

/// The first of the reminders that come within EARLY_S.
pub fn soon(d: &SavedData, now: i64) -> Option<i64> {
    active(d).iter().filter_map(|r| r.next(now)).filter(|at| at - now <= EARLY_S).min()
}

/// After any change of the saved data: a reminder that was changed, or could not go off before,
/// starts counting now. One set to a time that has just passed comes the next time.
pub fn settle(before: &SavedData, after: &mut SavedData, now: i64) {
    for w in [true, false] {
        let (a, b) = (for_direction(&before.reminders, w), for_direction(&after.reminders, w));
        if a != b || usable(before, &a) != usable(after, &b) {
            after.reminded.set(w, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::saved::SavedPoint;

    fn at(y: i64, m: u32, d: u32, h: u32, mi: u32) -> i64 {
        time::at(time::Date { y, m, d }, h, mi)
    }
    fn morning() -> LeaveReminder {
        LeaveReminder { enabled: true, ..LeaveReminder::new(true) }
    }
    fn place(name: &str) -> Option<SavedPoint> {
        Some(SavedPoint { name: name.into(), latitude: 51.05, longitude: 3.72, stop_entity: None, stop_number: None, detail: None, is_my_location: false })
    }
    fn data(list: Vec<LeaveReminder>) -> SavedData {
        SavedData { reminders: list, home: place("Home street"), work: place("Work street"), ..Default::default() }
    }

    // The Android app's own cases (LeaveReminderTest.kt).
    #[test]
    fn next_times() {
        let r = morning();
        // Tuesday 22 December 2026.
        assert_eq!(r.next(at(2026, 12, 22, 6, 0)), Some(at(2026, 12, 22, 7, 30)));
        assert_eq!(r.next(at(2026, 12, 22, 7, 30)), Some(at(2026, 12, 23, 7, 30)));
        // Friday evening: Monday.
        assert_eq!(r.next(at(2026, 12, 25, 18, 0)), Some(at(2026, 12, 28, 7, 30)));
        let sundays = LeaveReminder { days: vec![7], ..morning() };
        assert_eq!(sundays.next(at(2026, 12, 27, 8, 0)), Some(at(2027, 1, 3, 7, 30)));
        for off in [LeaveReminder { enabled: false, ..morning() }, LeaveReminder { days: vec![], ..morning() }, LeaveReminder { minute_of_day: 5000, ..morning() }] {
            assert_eq!(off.next(at(2026, 12, 22, 6, 0)), None);
        }
    }

    #[test]
    fn clock_changes() {
        // Sunday 28 March 2027: 02:00 becomes 03:00.
        let night = LeaveReminder { minute_of_day: 150, days: vec![7], ..morning() };
        assert_eq!(night.next(at(2027, 3, 27, 12, 0)), Some(at(2027, 3, 28, 3, 30)));
        // Sunday 25 October 2026 has 25 hours; Monday's 07:30 is still 07:30.
        let next = morning().next(at(2026, 10, 24, 12, 0)).unwrap();
        assert_eq!((next, time::clock(next)), (at(2026, 10, 26, 7, 30), "07:30".to_string()));
    }

    #[test]
    fn woken_a_little_early() {
        let home = LeaveReminder { enabled: true, minute_of_day: 451, ..LeaveReminder::new(false) };
        let d = data(vec![morning(), home]);
        let t = at(2026, 12, 22, 7, 30);
        assert_eq!(soon(&d, t - 60), Some(t));
        assert_eq!(soon(&d, t), Some(t + 60));
        assert_eq!(soon(&d, t + 60), None);
        assert_eq!(soon(&d, t - EARLY_S - 1), None);
    }

    #[test]
    fn late_but_not_too_late_and_only_once() {
        let mut d = data(vec![morning()]);
        let t = at(2026, 12, 22, 7, 30);
        assert_eq!(due(&d, t - 1), vec![]);
        assert_eq!(due(&d, t), vec![(true, t)]);
        assert_eq!(due(&d, t + 64 * 60), vec![(true, t)]);
        assert_eq!(due(&d, t + 65 * 60), vec![]);
        d.reminded.set(true, t);
        assert_eq!(due(&d, t + 60), vec![]);
        assert_eq!(due(&d, t + 86_400), vec![(true, t + 86_400)]);
        // The clock ran ahead by a month when it was last shown: it still comes.
        d.reminded.set(true, t + 30 * 86_400);
        assert_eq!(due(&d, t), vec![(true, t)]);
        // Just before midnight, seen just after it.
        let late = LeaveReminder { minute_of_day: 1435, ..morning() };
        let t = at(2026, 12, 22, 23, 55);
        assert_eq!(due(&data(vec![late]), t + 900), vec![(true, t)]);
        // Not without both places.
        assert_eq!(due(&SavedData { work: None, ..data(vec![morning()]) }, at(2026, 12, 22, 7, 30)), vec![]);
    }

    #[test]
    fn a_change_never_brings_up_a_time_that_has_passed() {
        let now = at(2026, 12, 22, 7, 45);
        let before = data(vec![]);
        let mut after = data(vec![morning()]);
        settle(&before, &mut after, now);
        assert_eq!(due(&after, now + 10), vec![]);
        // Another way's reminder isn't touched by it.
        let evening = LeaveReminder { enabled: true, ..LeaveReminder::new(false) };
        let t = at(2026, 12, 22, 17, 0);
        let mut both = data(with(&after.reminders, evening.clone()));
        both.reminded = after.reminded;
        let was = both.clone();
        both.reminders = with(&both.reminders, LeaveReminder { minute_of_day: 400, ..morning() });
        settle(&was, &mut both, t + 5);
        assert_eq!(due(&both, t + 6), vec![(false, t)]);
        // Home saved again after the time: not at once either.
        let mut home_back = both.clone();
        settle(&SavedData { home: None, ..both }, &mut home_back, t + 60);
        assert_eq!(due(&home_back, t + 61), vec![]);
    }

    #[test]
    fn one_reminder_per_direction() {
        let list = with(&with(&with(&[], morning()), LeaveReminder::new(false)), LeaveReminder { minute_of_day: 480, ..morning() });
        assert_eq!(list.len(), 2);
        assert_eq!(for_direction(&list, true).clock(), "08:00");
        assert_eq!(for_direction(&list, false).clock(), "17:00");
        assert!(!for_direction(&[], true).enabled);
    }

    #[test]
    fn reads_what_android_writes() {
        let r: LeaveReminder = serde_json::from_str(r#"{"toWork":false,"enabled":true,"minuteOfDay":1000,"days":[5,1]}"#).unwrap();
        assert_eq!(r, LeaveReminder { to_work: false, enabled: true, minute_of_day: 1000, days: vec![1, 5] });
        assert_eq!(serde_json::to_string(&r).unwrap(), r#"{"toWork":false,"enabled":true,"minuteOfDay":1000,"days":[1,5]}"#);
        // Left out: the direction's own defaults.
        assert_eq!(serde_json::from_str::<LeaveReminder>(r#"{"toWork":false}"#).unwrap(), LeaveReminder::new(false));
    }
}
