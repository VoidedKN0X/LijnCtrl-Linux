// SPDX-License-Identifier: GPL-3.0-only
//! Departures, disruptions and towns, with the caches that keep calls to De Lijn down
//! (DepartureRepository.kt, TimetableCache.kt, DisruptionRepository.kt, TownRepository.kt).

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::api::delijn::{self, ApiDisruption, ApiStop, LineKey, StopKey, StopSearchResponse};
use crate::api::departures::{self, Departure, Disruption};
use crate::data::{saved, sealed};
use crate::time::{self, Date};

// ---------------------------------------------------------------- timetables

/// A kept timetable is used for this long after it was fetched.
const TT_MAX_AGE_MS: i64 = 6 * 60 * 60 * 1000;
const TT_MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Serialize, Deserialize, Clone)]
struct CachedTimetable {
    entity: String,
    number: String,
    date: String,
    #[serde(rename = "fetchedAt")]
    fetched_at: i64,
    departures: Vec<Departure>,
}

#[derive(Serialize, Deserialize, Default)]
struct TimetableFile {
    timetables: Vec<CachedTimetable>,
}

struct Timetables {
    memory: HashMap<(StopKey, Date), Vec<Departure>>,
    /// Kept on the phone (saved stops only), fetched within TT_MAX_AGE_MS.
    kept: HashMap<(StopKey, Date), (i64, Vec<Departure>)>,
    loaded: bool,
    dirty_since: Option<i64>,
}

static TT: Mutex<Option<Timetables>> = Mutex::new(None);

fn tt_path() -> std::path::PathBuf {
    gtk::glib::user_cache_dir().join("lijnctrl").join("timetables.bin")
}

/// Whether a kept timetable of `date` fetched at `fetched` may still be used.
fn usable(fetched: i64, date: Date, now: i64, today: Date) -> bool {
    let age = now - fetched;
    (0..=TT_MAX_AGE_MS).contains(&age) && date >= today.plus(-1)
}

fn with_tt<T>(f: impl FnOnce(&mut Timetables) -> T) -> T {
    let mut g = TT.lock().unwrap();
    let t = g.get_or_insert_with(|| Timetables { memory: HashMap::new(), kept: HashMap::new(), loaded: false, dirty_since: None });
    if !t.loaded {
        t.loaded = true;
        let p = tt_path();
        let small = std::fs::metadata(&p).map(|m| m.len() <= TT_MAX_FILE_BYTES).unwrap_or(false);
        let bytes = std::fs::read(&p).ok().filter(|b| small && sealed::is_sealed(b));
        let opened = bytes.map(|b| sealed::open(&b));
        if matches!(opened, Some(Err(sealed::Fault::Silent))) {
            // The keyring doesn't answer now: looked at again the next time.
            t.loaded = false;
            return f(t);
        }
        match opened.and_then(|b| b.ok()).and_then(|b| serde_json::from_slice::<TimetableFile>(&b).ok()) {
            Some(file) => {
                let (now, today) = (time::now_ms(), time::today());
                let saved = saved::get();
                for c in file.timetables {
                    let k = StopKey::new(c.entity, c.number);
                    let Some(d) = Date::parse(&c.date) else { continue };
                    if usable(c.fetched_at, d, now, today) && saved.is_saved(&k) {
                        t.kept.insert((k, d), (c.fetched_at, c.departures));
                    }
                }
            }
            None => {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    f(t)
}

/// Writes the kept timetables a few seconds after the last change (sealed only).
fn schedule_tt_save() {
    let now = time::now_ms();
    with_tt(|t| t.dirty_since = Some(now));
    crate::rt::rt().spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(4)).await;
        let snapshot = with_tt(|t| {
            if t.dirty_since != Some(now) || !t.loaded {
                return None;
            }
            t.dirty_since = None;
            let (n, today) = (time::now_ms(), time::today());
            let saved = saved::get();
            t.kept.retain(|(k, d), (f, _)| usable(*f, *d, n, today) && saved.is_saved(k));
            Some(TimetableFile {
                timetables: t.kept.iter().map(|((k, d), (f, l))| CachedTimetable { entity: k.entity.clone(), number: k.number.clone(), date: d.to_string(), fetched_at: *f, departures: l.clone() }).collect(),
            })
        });
        if let Some(file) = snapshot {
            let _ = tokio::task::spawn_blocking(move || {
                if file.timetables.is_empty() {
                    let _ = std::fs::remove_file(tt_path());
                } else if let Ok(j) = serde_json::to_vec(&file) {
                    sealed::write_sealed_only(&tt_path(), &j);
                }
            })
            .await;
        }
    });
}

/// A stop was removed from the saved stops: its kept timetables go too.
pub fn forget_unsaved_timetables() {
    let saved = saved::get();
    if with_tt(|t| t.kept.keys().any(|(k, _)| !saved.is_saved(k))) {
        schedule_tt_save();
    }
}

/// The day's timetable at `stop`, from memory or the phone when it was already fetched.
pub async fn timetable(stop: &StopKey, date: Date) -> anyhow::Result<Vec<Departure>> {
    let now = time::now_ms();
    let today = time::today();
    if let Some(l) = with_tt(|t| {
        t.memory.get(&(stop.clone(), date)).cloned().or_else(|| t.kept.get(&(stop.clone(), date)).filter(|(f, _)| usable(*f, date, now, today)).map(|(_, l)| l.clone()))
    }) {
        return Ok(l);
    }
    let s = delijn::timetable(stop, date).await?;
    let list = departures::at_stop(&s, &stop.number);
    let persist = saved::get().is_saved(stop);
    with_tt(|t| {
        t.memory.retain(|(_, d), _| *d >= today.plus(-1));
        t.memory.insert((stop.clone(), date), list.clone());
        if persist {
            t.kept.insert((stop.clone(), date), (now, list.clone()));
        }
    });
    if persist {
        schedule_tt_save();
    }
    Ok(list)
}

/// Timetable departures from now on: today's, plus tomorrow's late in the evening or when today has
/// fewer than `max` left. A failed timetable just means fewer extra departures.
pub async fn upcoming_timetable(stop: &StopKey, now: i64, max: usize) -> Vec<Departure> {
    let today = time::today();
    let hour = time::local(now).hour;
    let mut ahead = vec![];
    // Trips just after midnight still belong to yesterday's service day.
    if hour < 4 {
        ahead.extend(timetable(stop, today.plus(-1)).await.unwrap_or_default());
    }
    ahead.extend(timetable(stop, today).await.unwrap_or_default());
    ahead.retain(|d| d.scheduled > now - 60);
    if ahead.len() < max || hour >= 21 {
        ahead.extend(timetable(stop, today.plus(1)).await.unwrap_or_default());
    }
    ahead.sort_by_key(|d| d.scheduled);
    ahead
}

/// The next `max` departures at one stop, live where possible. Only when both the live feed and the
/// timetable fail is it an error.
pub async fn upcoming(stop: &StopKey, max: usize) -> anyhow::Result<Vec<Departure>> {
    let now = time::now();
    let live = delijn::realtime(stop, max).await.map(|s| departures::at_stop(&s, &stop.number));
    let planned = upcoming_timetable(stop, now, max).await;
    match live {
        Err(e) if planned.is_empty() => Err(e),
        live => Ok(departures::merge(&live.unwrap_or_default(), &planned, now, max)),
    }
}

/// Tops up live departures already fetched with the timetable.
pub async fn top_up(stop: &StopKey, live: Vec<Departure>, max: usize) -> Vec<Departure> {
    let now = time::now();
    let planned = upcoming_timetable(stop, now, max).await;
    departures::merge(&live, &planned, now, max)
}

// ---------------------------------------------------------------- disruptions

const DIS_TTL_MS: i64 = 10 * 60 * 1000;
const DIS_RETRY_MS: i64 = 2 * 60 * 1000;

static DIS: Mutex<Option<HashMap<String, (i64, i64, Vec<ApiDisruption>)>>> = Mutex::new(None);
static DIS_GATE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);

async fn cached<F: std::future::Future<Output = anyhow::Result<Vec<ApiDisruption>>>>(key: String, fetch: F) -> Vec<ApiDisruption> {
    let now = time::now_ms();
    if let Some(l) = DIS.lock().unwrap().as_ref().and_then(|m| m.get(&key)).filter(|(at, ttl, _)| now - at < *ttl).map(|(_, _, l)| l.clone()) {
        return l;
    }
    let result = {
        let _p = DIS_GATE.acquire().await;
        fetch.await
    };
    let ok = result.is_ok();
    let list = result.unwrap_or_default();
    let mut g = DIS.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    m.retain(|_, (at, ttl, _)| now - *at <= *ttl);
    m.insert(key, (now, if ok { DIS_TTL_MS } else { DIS_RETRY_MS }, list.clone()));
    list
}

/// Disruptions and diversions at `stop` today.
pub async fn at_stop(stop: StopKey) -> Vec<ApiDisruption> {
    let s2 = stop.clone();
    cached(format!("s:{stop}"), async move {
        let (a, b) = futures_util::join!(delijn::stop_disruptions(&s2), delijn::stop_diversions(&s2));
        match (a, b) {
            (Err(e), Err(_)) => Err(e),
            (a, b) => Ok(departures::dedup(a.unwrap_or_default().into_iter().chain(b.unwrap_or_default()).collect())),
        }
    })
    .await
}

/// Disruptions and diversions on one direction of a line today.
pub async fn on_line(line: LineKey, direction: String) -> Vec<ApiDisruption> {
    let key = format!("l:{line}:{}", direction.to_uppercase());
    cached(key, async move { delijn::line_disruptions(&line, &direction).await.map(departures::dedup) }).await
}

/// Per departure (by match key): the disruptions that affect it, from the stop's own list and, with
/// `with_lines`, everything reported on its line direction.
pub async fn for_departures(stop: StopKey, deps: Vec<Departure>, language: String, with_lines: bool) -> HashMap<String, Vec<Disruption>> {
    let stop_list: Vec<Disruption> = at_stop(stop).await.iter().map(|d| departures::localized(d, &language)).collect();
    let mut line_map: HashMap<(LineKey, String), Vec<Disruption>> = HashMap::new();
    if with_lines {
        let mut dirs: Vec<(LineKey, String)> = deps.iter().filter_map(|d| Some((d.line_key()?, d.direction.clone()?))).collect();
        dirs.sort();
        dirs.dedup();
        let futs = dirs.into_iter().map(|(l, dir)| {
            let language = language.clone();
            async move {
                let list = on_line(l.clone(), dir.clone()).await.iter().map(|d| departures::localized(d, &language)).collect::<Vec<_>>();
                ((l, dir.to_uppercase()), list)
            }
        });
        line_map = futures_util::future::join_all(futs).await.into_iter().collect();
    }
    let mut out = HashMap::new();
    for d in &deps {
        let mut list: Vec<Disruption> = stop_list.iter().filter(|x| x.affects(d)).cloned().collect();
        if let (Some(l), Some(dir)) = (d.line_key(), &d.direction) {
            if let Some(more) = line_map.get(&(l, dir.to_uppercase())) {
                list.extend(more.iter().cloned());
            }
        }
        let mut seen = HashSet::new();
        list.retain(|x| seen.insert(x.identity()));
        if !list.is_empty() {
            out.insert(d.match_key(), list);
        }
    }
    out
}

// ---------------------------------------------------------------- towns and search

/// A town or village to browse all stops of.
#[derive(Clone, Debug)]
pub struct Town {
    pub number: String,
    pub name: String,
    pub part_of: Option<String>,
}

static TOWNS: tokio::sync::Mutex<Option<Vec<Town>>> = tokio::sync::Mutex::const_new(None);

/// Lower case without accents, for matching.
pub fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            'ÿ' | 'ý' => 'y',
            c => c,
        })
        .collect()
}

/// De Lijn writes towns in capitals ("KNOKKE-HEIST"); show them as "Knokke-Heist".
pub fn title_case(s: &str) -> String {
    if s != s.to_uppercase() {
        return s.to_string();
    }
    s.to_lowercase()
        .split(' ')
        .map(|w| {
            w.split('-')
                .map(|p| {
                    let mut c = p.chars();
                    match c.next() {
                        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join("-")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Towns whose name (or a word of it) starts with `query`, best matches first. Never fails.
pub async fn towns_matching(query: String, max: usize) -> Vec<Town> {
    let q = fold(query.trim());
    if q.chars().count() < 2 {
        return vec![];
    }
    let mut g = TOWNS.lock().await;
    if g.is_none() {
        if let Ok(list) = delijn::municipalities().await {
            let mut towns: Vec<Town> = list
                .into_iter()
                .filter_map(|m| {
                    let name = m.name.filter(|n| !n.trim().is_empty())?;
                    let part_of = m.main.and_then(|x| x.name).filter(|x| !x.trim().is_empty() && !x.eq_ignore_ascii_case(&name)).map(|x| title_case(&x));
                    Some(Town { number: m.number, name: title_case(&name), part_of })
                })
                .collect();
            towns.sort_by(|a, b| a.name.cmp(&b.name));
            *g = Some(towns);
        }
    }
    let list = g.clone().unwrap_or_default();
    let mut out: Vec<Town> = list.into_iter().filter(|t| fold(&t.name).starts_with(&q) || fold(&t.name).split([' ', '-']).any(|w| w.starts_with(&q))).collect();
    out.sort_by_key(|t| (fold(&t.name) != q, t.part_of.is_some(), t.name.len()));
    out.truncate(max);
    out
}

pub const SEARCH_PAGE: usize = 40;

/// Stop search that doesn't care about word order: when the query as typed finds nothing, each word
/// is searched on its own and the stops containing every word (in their name or town) are kept.
pub async fn search_stops_any_order(q: String) -> anyhow::Result<StopSearchResponse> {
    let direct = delijn::search_stops(&q, SEARCH_PAGE, 0, None).await?;
    let mut words: Vec<String> = q.split_whitespace().map(fold).filter(|w| w.chars().count() >= 3).collect();
    words.dedup();
    if !direct.stops.is_empty() || words.len() < 2 {
        return Ok(direct);
    }
    let futs = words.iter().take(4).map(|w| async move { delijn::search_stops(w, 100, 0, None).await.map(|r| r.stops).unwrap_or_default() });
    let mut found: Vec<ApiStop> = futures_util::future::join_all(futs).await.into_iter().flatten().collect();
    let mut seen = HashSet::new();
    found.retain(|s| seen.insert(s.key()));
    let text = |s: &ApiStop| fold(&[s.name.clone(), s.long_name.clone(), s.municipality.clone()].into_iter().flatten().collect::<Vec<_>>().join(" "));
    let matching: Vec<ApiStop> = found.into_iter().filter(|s| words.iter().all(|w| text(s).contains(w.as_str()))).collect();
    Ok(StopSearchResponse::of(matching))
}

/// The number on a stop sign: tried in its own region first (the first digit), then the others.
pub async fn find_by_number(number: String) -> Option<ApiStop> {
    let first: String = number.chars().take(1).collect();
    let mut entities = vec![first];
    for e in ["1", "2", "3", "4", "5"] {
        if !entities.iter().any(|x| x == e) {
            entities.push(e.into());
        }
    }
    for e in entities {
        if let Ok(s) = delijn::stop(&StopKey::new(e, number.clone())).await {
            return Some(s);
        }
    }
    None
}

/// Stops near a place, widening the circle until there's a handful (up to 2 km).
pub async fn stops_near_place(lat: f64, lon: f64) -> anyhow::Result<Vec<delijn::ApiNearbyStop>> {
    let mut found = vec![];
    for radius in [500, 1000, 2000] {
        let mut l: Vec<_> = delijn::stops_nearby(lat, lon, 30, radius).await?.stops.into_iter().filter(|s| s.is_de_lijn()).collect();
        l.sort_by_key(|s| s.metres().unwrap_or(i64::MAX));
        found = l;
        if found.len() >= 4 {
            break;
        }
    }
    Ok(found)
}

/// What to look for in the live feed to find the bus or tram of one ride of a planned route
/// (RideTargets.kt): the ride's trip, looked up at your stop, with every stop of it and its time moved
/// by the delay at your stop, so the bus is found wherever it is on its trip. Falls back to just the
/// stops where you get on and off.
pub async fn ride_target(leg: &crate::api::transitous::JourneyLeg) -> Option<crate::api::gtfs::LiveTarget> {
    use crate::api::gtfs::LiveTarget;
    let mut basic_stops = HashMap::new();
    if let Some(s) = &leg.from_stop {
        basic_stops.insert(s.number.clone(), leg.start);
    }
    if let Some(s) = &leg.to_stop {
        basic_stops.insert(s.number.clone(), leg.end);
    }
    let basic = if basic_stops.is_empty() { None } else { Some(LiveTarget { stops: basic_stops.clone(), trip_number: leg.trip.clone() }) };
    let from = leg.from_stop.clone()?;
    let Ok(deps) = upcoming(&from, 30).await else { return basic };
    crate::data::lines::ensure(deps.iter().filter_map(|d| d.line_key()).collect()).await;
    let planned = leg.scheduled_start.unwrap_or(leg.start);
    let same = |d: &Departure| -> bool {
        if let (Some(trip), Some(line)) = (&leg.trip, &leg.line) {
            return d.trip.as_deref() == Some(trip.as_str()) && d.line_key().as_ref() == Some(line);
        }
        let Some(k) = d.line_key() else { return false };
        let number = crate::data::lines::get(&k).map(|i| i.public_number).unwrap_or(k.line);
        let Some(badge) = &leg.badge else { return false };
        number.eq_ignore_ascii_case(badge) && ((d.scheduled - planned).abs() <= 180 || (d.time() - leg.start).abs() <= 120)
    };
    let Some(d) = deps.iter().find(|d| same(d)) else { return basic };
    let (Some(line), Some(dir), Some(trip), Some(date)) = (d.line_key(), d.direction.clone(), d.trip.clone(), d.service_day()) else { return basic };
    let Ok(sched) = delijn::trip(&line, &dir, &trip, date).await else { return basic };
    let delay = d.time() - d.scheduled;
    let mut stops = basic_stops;
    for p in sched.trips.first().map(|t| t.passages.clone()).unwrap_or_default() {
        let Some(n) = p.stop_number.clone() else { continue };
        let at = time::parse_local(p.realtime.as_deref()).or_else(|| time::parse_local(p.scheduled.as_deref()).map(|s| s + delay));
        if let Some(at) = at {
            stops.insert(n, at);
        }
    }
    if stops.len() < 2 { basic } else { Some(LiveTarget { stops, trip_number: Some(trip) }) }
}
