// SPDX-License-Identifier: GPL-3.0-only
//! Departures and disruptions as the app shows them (Departures.kt).

use serde::{Deserialize, Serialize};

use crate::api::delijn::{ApiDisruption, ApiPassage, ApiStopSchedule, LineKey};
use crate::time::{self, Date};

/// A departure as the app shows it. Times are UTC seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Departure {
    pub id: String,
    pub stop: Option<String>,
    pub entity: Option<String>,
    pub line: Option<String>,
    pub direction: Option<String>,
    /// The trip (rit) number, to open the trip page.
    pub trip: Option<String>,
    /// The day the trip belongs to (a trip after midnight still belongs to the day before), yyyy-MM-dd.
    pub service_date: Option<String>,
    pub destination: String,
    #[serde(default)]
    pub vias: Vec<String>,
    pub scheduled: i64,
    /// The live prediction, or None when De Lijn has none for this trip.
    pub predicted: Option<i64>,
    #[serde(default)]
    pub cancelled: bool,
    /// De Lijn tracks this vehicle live right now.
    #[serde(default)]
    pub live: bool,
}

impl Departure {
    /// When it actually leaves: the prediction if there is one, otherwise the timetable.
    pub fn time(&self) -> i64 {
        self.predicted.unwrap_or(self.scheduled)
    }
    pub fn line_key(&self) -> Option<LineKey> {
        Some(LineKey::new(self.entity.clone()?, self.line.clone()?))
    }
    /// Matches the same passage in the live feed and the timetable.
    pub fn match_key(&self) -> String {
        match (self.line_key(), &self.trip) {
            (Some(l), Some(t)) => format!("{l}_{}_{t}_{}", self.direction.as_deref().unwrap_or("null"), self.stop.as_deref().unwrap_or("null")),
            _ => self.id.clone(),
        }
    }
    /// Minutes late (positive) or early (negative), rounded; None without a prediction.
    pub fn delay_minutes(&self) -> Option<i64> {
        self.predicted.map(|p| ((p - self.scheduled) as f64 / 60.0).round() as i64)
    }
    pub fn service_day(&self) -> Option<Date> {
        self.service_date.as_deref().and_then(Date::parse)
    }
    pub fn with_stop(mut self, stop: &str) -> Self {
        if self.stop.is_none() {
            self.stop = Some(stop.to_string());
        }
        self
    }
}

/// doorkomstId starts with the service day: "2026-10-11_2004_234_16_204911".
fn service_date_of(id: Option<&str>) -> Option<Date> {
    id.and_then(Date::parse)
}

pub fn to_departure(p: &ApiPassage) -> Option<Departure> {
    let sched = time::parse_local(p.scheduled.as_deref())?;
    let statuses: Vec<String> = p.statuses.iter().map(|s| s.to_uppercase()).collect();
    // Already left: not a departure any more.
    if statuses.iter().any(|s| s == "VERSTREKEN") {
        return None;
    }
    let pred = time::parse_local(p.realtime.as_deref());
    let cancelled = statuses.iter().any(|s| s == "GESCHRAPT");
    let nonblank = |s: &Option<String>| s.clone().filter(|x| !x.trim().is_empty());
    let (entity, line) = match (&p.entity, &p.line) {
        (Some(e), Some(l)) => (Some(e.clone()), Some(l.clone())),
        _ => (None, None),
    };
    Some(Departure {
        id: p.id.clone().unwrap_or_else(|| {
            format!("{}_{}_{}_{}", p.entity.as_deref().unwrap_or("null"), p.line.as_deref().unwrap_or("null"), p.trip.as_deref().unwrap_or("null"), p.scheduled.as_deref().unwrap_or("null"))
        }),
        stop: None,
        entity,
        line,
        direction: p.direction.clone(),
        trip: p.trip.clone(),
        service_date: service_date_of(p.id.as_deref()).or_else(|| p.scheduled.as_deref().and_then(Date::parse)).map(|d| d.to_string()),
        destination: nonblank(&p.destination).or_else(|| nonblank(&p.place_destination)).or_else(|| p.destination_short.clone()).unwrap_or_default(),
        vias: p.vias.iter().filter(|v| !v.trim().is_empty()).cloned().collect(),
        scheduled: sched,
        predicted: pred,
        cancelled,
        live: statuses.iter().any(|s| s == "REALTIME") && pred.is_some(),
    })
}

/// Departures of one schedule, per stop number, soonest first.
pub fn by_stop(s: &ApiStopSchedule) -> Vec<(String, Vec<Departure>)> {
    s.stops
        .iter()
        .map(|sp| {
            let stop = sp.stop.clone().unwrap_or_default();
            let mut list: Vec<Departure> = sp.passages.iter().filter_map(to_departure).map(|mut d| {
                d.stop = sp.stop.clone();
                d
            }).collect();
            list.sort_by_key(|d| d.time());
            (stop, list)
        })
        .collect()
}

/// The departures at `number` in a schedule (or all of them when it doesn't say which stop).
pub fn at_stop(s: &ApiStopSchedule, number: &str) -> Vec<Departure> {
    let all = by_stop(s);
    if let Some((_, l)) = all.iter().find(|(n, _)| n == number) {
        return l.clone();
    }
    let mut l: Vec<Departure> = all.into_iter().flat_map(|(_, l)| l).collect();
    l.sort_by_key(|d| d.time());
    l
}

/// The live feed only covers the next stretch of time and only trips De Lijn is tracking. This adds
/// the timetable's departures the live feed doesn't mention, leaving out ones that already left, and
/// keeps the soonest `max`.
pub fn merge(live: &[Departure], timetable: &[Departure], now: i64, max: usize) -> Vec<Departure> {
    let mut keys = std::collections::HashSet::new();
    for d in live {
        keys.insert(d.id.clone());
        keys.insert(d.match_key());
    }
    let cutoff = now - 60;
    let mut out: Vec<Departure> = live.iter().filter(|d| d.cancelled || d.time() > cutoff).cloned().collect();
    out.extend(timetable.iter().filter(|d| !keys.contains(&d.id) && !keys.contains(&d.match_key()) && d.scheduled > cutoff).cloned());
    out.sort_by_key(|d| d.time());
    out.truncate(max);
    out
}

/// One line direction a disruption is about; `direction` (HEEN / TERUG) can be missing.
#[derive(Clone, Debug, PartialEq)]
pub struct DisruptionLine {
    pub line: LineKey,
    pub direction: Option<String>,
}

/// A disruption or diversion in the language the user picked, falling back to Dutch.
#[derive(Clone, Debug, PartialEq)]
pub struct Disruption {
    pub title: String,
    pub text: String,
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub lines: Vec<LineKey>,
    pub directions: Vec<DisruptionLine>,
}

impl Disruption {
    /// Same message, whichever list it came from.
    pub fn identity(&self) -> String {
        format!("{}|{}", self.title.to_lowercase(), self.text.to_lowercase())
    }
    /// It's about `line` (in `direction`, when both sides say which way).
    pub fn affects_line(&self, line: &LineKey, direction: Option<&str>) -> bool {
        self.directions.iter().any(|d| {
            &d.line == line
                && (d.direction.as_deref().is_none_or(|x| x.trim().is_empty())
                    || direction.is_none_or(|x| x.trim().is_empty())
                    || d.direction.as_deref().unwrap_or("").eq_ignore_ascii_case(direction.unwrap_or("")))
        })
    }
    /// A stop disruption affects a departure when it names its line (and direction), or no lines at all.
    pub fn affects(&self, d: &Departure) -> bool {
        if self.directions.is_empty() {
            return self.lines.is_empty();
        }
        match d.line_key() {
            Some(l) => self.affects_line(&l, d.direction.as_deref()),
            None => false,
        }
    }
}

pub fn localized(d: &ApiDisruption, language: &str) -> Disruption {
    let pick = |m: &std::collections::HashMap<String, String>, plain: &Option<String>| {
        m.get(language).filter(|s| !s.trim().is_empty()).cloned().or_else(|| plain.clone()).or_else(|| m.get("nederlands").cloned()).unwrap_or_default()
    };
    let mut lines: Vec<LineKey> = vec![];
    let mut directions: Vec<DisruptionLine> = vec![];
    for ld in &d.line_directions {
        let k = LineKey::new(ld.entity.clone(), ld.line.clone());
        if !lines.contains(&k) {
            lines.push(k.clone());
        }
        let dl = DisruptionLine { line: k, direction: ld.direction.clone() };
        if !directions.contains(&dl) {
            directions.push(dl);
        }
    }
    Disruption {
        title: pick(&d.titles, &d.title).trim().to_string(),
        text: pick(&d.descriptions, &d.description).trim().to_string(),
        start: time::parse_local(d.period.as_ref().and_then(|p| p.start.as_deref())),
        end: time::parse_local(d.period.as_ref().and_then(|p| p.end.as_deref())),
        lines,
        directions,
    }
}

/// Same disruption (title and description), whichever list it came from.
pub fn dedup(list: Vec<ApiDisruption>) -> Vec<ApiDisruption> {
    let mut seen = std::collections::HashSet::new();
    list.into_iter().filter(|d| seen.insert((d.title.clone(), d.description.clone()))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dep(id: &str, sched: i64, pred: Option<i64>) -> Departure {
        Departure {
            id: id.into(),
            stop: Some("1".into()),
            entity: Some("2".into()),
            line: Some("7".into()),
            direction: Some("HEEN".into()),
            trip: Some(id.into()),
            service_date: None,
            destination: "X".into(),
            vias: vec![],
            scheduled: sched,
            predicted: pred,
            cancelled: false,
            live: pred.is_some(),
        }
    }

    #[test]
    fn merging() {
        let live = vec![dep("a", 1000, Some(1100))];
        let tt = vec![dep("a", 1000, None), dep("b", 2000, None), dep("c", 100, None)];
        let m = merge(&live, &tt, 900, 5);
        assert_eq!(m.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), vec!["a", "b"]);
        assert_eq!(m[0].predicted, Some(1100));
    }

    /// A cancelled trip stays on the board, once, and doesn't come back from the timetable.
    #[test]
    fn cancelled_trips() {
        let mut gone = dep("a", 1000, None);
        gone.cancelled = true;
        // The timetable knows the same passage under another id (same line, trip, direction, stop).
        let mut twin = dep("a", 1000, None);
        twin.id = "timetable-17".into();
        let m = merge(&[gone.clone()], &[twin, dep("b", 1300, None)], 900, 5);
        assert_eq!(m.iter().map(|d| (d.id.as_str(), d.cancelled)).collect::<Vec<_>>(), vec![("a", true), ("b", false)]);
        // Still shown just after its time, as a departure that just left is.
        assert_eq!(merge(&[gone], &[], 1050, 5).len(), 1);
    }

    /// Live times decide the order and what has left; the timetable only fills the gaps.
    #[test]
    fn order_and_cutoff() {
        // "a" runs late and now leaves after "b"; "c" left more than a minute ago; "d" left 30 s ago.
        let live = vec![dep("a", 1000, Some(1500)), dep("c", 700, Some(800)), dep("d", 850, Some(870))];
        let tt = vec![dep("b", 1200, None), dep("a", 1000, None), dep("e", 839, None), dep("f", 3000, None)];
        let m = merge(&live, &tt, 900, 10);
        assert_eq!(m.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), vec!["d", "b", "a", "f"]);
        assert_eq!(m[2].delay_minutes(), Some(8));
        assert_eq!(merge(&live, &tt, 900, 2).len(), 2);
        assert!(merge(&[], &[], 900, 5).is_empty());
    }

    /// Late evening in Belgium: the trips after midnight follow the ones before it.
    #[test]
    fn across_midnight() {
        let day = crate::time::Date { y: 2026, m: 10, d: 24 };
        let (t2355, t0005, t0230) = (crate::time::at(day, 23, 55), crate::time::at(day, 24, 5), crate::time::at(day, 26, 30));
        let mut night = dep("n", t0005, Some(t0005 + 120));
        night.service_date = Some(day.to_string());
        let m = merge(&[night], &[dep("late", t0230, None), dep("eve", t2355, None)], crate::time::at(day, 23, 50), 5);
        assert_eq!(m.iter().map(|d| crate::time::clock(d.time())).collect::<Vec<_>>(), vec!["23:55", "00:07", "02:30"]);
        assert_eq!(crate::time::local(m[1].time()).date, day.plus(1));
    }
}
