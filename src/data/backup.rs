// SPDX-License-Identifier: GPL-3.0-only
//! Export and import (SettingsFile.kt): saved stops and lines, line filters, Home and Work and the
//! plain settings, as JSON in the Android app's format. Never the API keys, PIN, or the app lock and
//! privacy switches; recent routes and which disruptions you were told about stay on the phone.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::data::prefs::{self, Prefs};
use crate::data::saved::{SavedData, SavedLine, SavedPoint, SavedStop};
use crate::leave::LeaveReminder;

const APP: &str = "LijnCtrl";
const FORMAT: i64 = 1;
pub const MAX_BYTES: usize = 512 * 1024;

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct ExportedSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nearby_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub use_transitous: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_history: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct SettingsExport {
    pub app: String,
    pub format: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    pub stops: Vec<SavedStop>,
    pub lines: Vec<SavedLine>,
    pub filters: BTreeMap<String, Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub home: Option<SavedPoint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work: Option<SavedPoint>,
    /// "Time to leave" reminders.
    pub reminders: Vec<LeaveReminder>,
    pub settings: ExportedSettings,
}

impl Default for SettingsExport {
    fn default() -> Self {
        Self { app: APP.into(), format: FORMAT, created: None, app_version: None, stops: vec![], lines: vec![], filters: BTreeMap::new(), home: None, work: None, reminders: vec![], settings: ExportedSettings::default() }
    }
}

/// Theme names as the Android app writes them.
fn theme_out(t: &str) -> &'static str {
    match t {
        "light" => "LIGHT",
        "dark" => "DARK",
        "black" => "BLACK",
        _ => "SYSTEM",
    }
}

fn theme_in(t: &str) -> Option<&'static str> {
    Some(match t {
        "LIGHT" => "light",
        "DARK" => "dark",
        "BLACK" => "black",
        "SYSTEM" => "system",
        _ => return None,
    })
}

fn radius_name(m: u32) -> String {
    format!("M{m}")
}

pub fn export(saved: &SavedData, p: &Prefs, created: String) -> String {
    let e = SettingsExport {
        created: Some(created),
        app_version: Some(env!("CARGO_PKG_VERSION").into()),
        stops: saved.stops.clone(),
        lines: saved.lines.clone(),
        filters: saved.filters.clone(),
        home: saved.home.clone(),
        work: saved.work.clone(),
        reminders: saved.reminders.clone(),
        settings: ExportedSettings {
            theme: Some(theme_out(&p.theme).into()),
            time_style: Some(p.time_style.clone()),
            // Left out while it still follows the phone.
            message_language: p.message_language.clone(),
            nearby_radius: Some(radius_name(p.nearby_radius)),
            use_transitous: Some(p.use_transitous),
            plan_history: Some(p.plan_history),
        },
        ..Default::default()
    };
    serde_json::to_string_pretty(&e).unwrap_or_default()
}

#[derive(Debug, PartialEq)]
pub enum ImportError {
    NotValid,
    TooNew,
}

fn digits(s: &str) -> bool {
    (1..=12).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

/// Reads and checks an export. Nothing changes here.
pub fn parse(text: &str) -> Result<SettingsExport, ImportError> {
    let e: SettingsExport = serde_json::from_str(text).map_err(|_| ImportError::NotValid)?;
    if e.app != APP {
        return Err(ImportError::NotValid);
    }
    if e.format > FORMAT {
        return Err(ImportError::TooNew);
    }
    let ok_stops = e.stops.iter().all(|s| digits(&s.entity) && digits(&s.number) && s.name.chars().count() <= 200);
    let ok_lines = e.lines.iter().all(|l| digits(&l.entity) && digits(&l.line) && l.public_number.chars().count() <= 20);
    if !ok_stops || !ok_lines || e.stops.len() > 500 || e.lines.len() > 500 {
        return Err(ImportError::NotValid);
    }
    Ok(e)
}

fn plausible(p: &SavedPoint) -> bool {
    !p.is_my_location && !p.name.trim().is_empty() && (-90.0..=90.0).contains(&p.latitude) && (-180.0..=180.0).contains(&p.longitude)
}

/// The saved data with the export's stops, lines, filters and Home/Work; recent routes and seen disruptions stay.
pub fn apply_saved(d: &mut SavedData, e: &SettingsExport) {
    let mut stops: Vec<SavedStop> = vec![];
    for s in &e.stops {
        if !stops.iter().any(|x| x.key() == s.key()) {
            stops.push(s.clone());
        }
    }
    let mut lines: Vec<SavedLine> = vec![];
    for l in &e.lines {
        if !lines.iter().any(|x| x.key() == l.key()) {
            lines.push(l.clone());
        }
    }
    d.stops = stops;
    d.lines = lines;
    d.filters = e
        .filters
        .iter()
        .filter(|(k, _)| k.len() <= 40)
        .map(|(k, v)| {
            let mut v: Vec<String> = v.iter().filter(|x| x.len() <= 40).cloned().collect();
            v.sort();
            v.dedup();
            (k.clone(), v)
        })
        .collect();
    d.home = e.home.clone().filter(plausible);
    d.work = e.work.clone().filter(plausible);
    // An export from before the reminders existed leaves the ones set on this phone alone.
    let mut reminders: Vec<LeaveReminder> = vec![];
    for r in e.reminders.iter().filter(|r| r.is_plausible()) {
        if !reminders.iter().any(|x| x.to_work == r.to_work) {
            reminders.push(r.clone());
        }
    }
    if !reminders.is_empty() {
        d.reminders = reminders;
    }
}

/// The settings with the export's preferences; anything missing or unknown keeps its value.
pub fn apply_settings(p: &mut Prefs, s: &ExportedSettings) {
    if let Some(t) = s.theme.as_deref().and_then(theme_in) {
        p.theme = t.into();
    }
    if let Some(t) = s.time_style.as_deref().filter(|t| *t == "MINUTES" || *t == "CLOCK") {
        p.time_style = t.into();
    }
    if let Some(l) = s.message_language.as_deref().filter(|l| prefs::MESSAGE_LANGUAGES.iter().any(|(n, _, _)| n == l)) {
        p.message_language = Some(l.into());
    }
    if let Some(r) = s.nearby_radius.as_deref().and_then(|r| r.strip_prefix('M')).and_then(|r| r.parse::<u32>().ok()).filter(|r| prefs::NEARBY_RADII.contains(r)) {
        p.nearby_radius = r;
    }
    if let Some(v) = s.use_transitous {
        p.use_transitous = v;
    }
    if let Some(v) = s.plan_history {
        p.plan_history = v;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut d = SavedData::default();
        d.stops.push(SavedStop { entity: "2".into(), number: "200553".into(), name: "Korenmarkt".into(), municipality: None, nickname: Some("Work".into()) });
        let text = export(&d, &Prefs::default(), "2026-12-13T12:00:00+01:00".into());
        let e = parse(&text).unwrap();
        assert_eq!(e.stops, d.stops);
        assert_eq!(e.settings.nearby_radius.as_deref(), Some("M1000"));
        assert_eq!(parse("{\"app\":\"LijnCtrl\",\"format\":2}").err(), Some(ImportError::TooNew));
        assert_eq!(parse("{\"app\":\"Other\"}").err(), Some(ImportError::NotValid));
    }

    #[test]
    fn a_backup_carries_the_reminders_and_an_old_one_leaves_them_alone() {
        let morning = LeaveReminder { enabled: true, ..LeaveReminder::new(true) };
        let saved = SavedData { reminders: vec![morning.clone()], ..Default::default() };
        let text = export(&saved, &Prefs::default(), "2026-12-13T12:00:00+01:00".into());
        let mut fresh = SavedData::default();
        apply_saved(&mut fresh, &parse(&text).unwrap());
        assert_eq!(fresh.reminders, vec![morning.clone()]);
        let mut kept = saved.clone();
        apply_saved(&mut kept, &parse("{\"app\":\"LijnCtrl\",\"format\":1}").unwrap());
        assert_eq!(kept.reminders, vec![morning.clone()]);
        let bad = SettingsExport { reminders: vec![LeaveReminder { minute_of_day: -4, ..morning.clone() }, LeaveReminder { days: vec![9], ..morning.clone() }], ..Default::default() };
        apply_saved(&mut kept, &bad);
        assert_eq!(kept.reminders, vec![morning]);
    }
}
