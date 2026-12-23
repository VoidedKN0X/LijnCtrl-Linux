// SPDX-License-Identifier: GPL-3.0-only
//! Routes, addresses and other operators' departures from Transitous (TransitousPlanner.kt): a free,
//! open-source, community-run journey planner with every Belgian operator and live delays. Only used
//! when you turn it on: the start and end of your route, what you type for places and the ids of
//! other operators' stops you open are then sent to api.transitous.org.

use serde::Deserialize;

use crate::api::delijn::{LineKey, StopKey};
use crate::api::departures::Departure;
use crate::api::{fail, read_limited, MAX_JSON_BYTES};
use crate::data::lines::LineInfo;
use crate::i18n::{f, t};
use crate::time;

pub const HOST: &str = "api.transitous.org";
pub const SOURCES_URL: &str = "https://transitous.org/sources/";
pub const SOURCE: &str = "transitous";
/// How many routes to show.
const WANTED: usize = 6;
/// At most this many requests per search.
const MAX_PAGES: usize = 3;
const SLACK_S: i64 = 60;
const NOW_SLACK_S: i64 = 180;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegMode {
    Walk,
    Bus,
    Tram,
    Metro,
    Train,
    Other,
}

impl LegMode {
    pub fn parse(s: &str) -> Self {
        match s.to_uppercase().as_str() {
            "WALK" => LegMode::Walk,
            "BUS" | "COACH" => LegMode::Bus,
            "TRAM" => LegMode::Tram,
            "SUBWAY" | "METRO" => LegMode::Metro,
            "RAIL" | "HIGHSPEED_RAIL" | "LONG_DISTANCE" | "NIGHT_RAIL" | "REGIONAL_FAST_RAIL" | "REGIONAL_RAIL" | "SUBURBAN" | "TRAIN" => LegMode::Train,
            _ => LegMode::Other,
        }
    }
}

/// One end of a route: a place, a stop, or "where I am now" (looked up when you plan).
#[derive(Clone, Debug, PartialEq)]
pub struct PlanPoint {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub stop: Option<StopKey>,
    pub detail: Option<String>,
    pub is_my_location: bool,
}

impl PlanPoint {
    pub fn my_location() -> Self {
        Self { name: t("My location").into(), lat: 0.0, lon: 0.0, stop: None, detail: None, is_my_location: true }
    }
    pub fn at(name: &str, lat: f64, lon: f64, stop: Option<StopKey>, detail: Option<String>) -> Self {
        Self { name: name.to_string(), lat, lon, stop, detail, is_my_location: false }
    }
}

/// A point on the map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LatLon {
    pub lat: f64,
    pub lon: f64,
}

/// One part of a journey: a walk, or a ride on one bus, tram or train.
#[derive(Clone, Debug)]
pub struct JourneyLeg {
    pub mode: LegMode,
    pub from_name: String,
    pub to_name: String,
    pub start: i64,
    pub end: i64,
    pub scheduled_start: Option<i64>,
    pub scheduled_end: Option<i64>,
    pub live: bool,
    pub cancelled: bool,
    pub badge: Option<String>,
    pub badge_background: Option<String>,
    pub badge_foreground: Option<String>,
    pub headsign: Option<String>,
    pub operator: Option<String>,
    pub stops_between: usize,
    pub distance_metres: Option<i64>,
    pub line: Option<LineKey>,
    pub direction: Option<String>,
    pub trip: Option<String>,
    pub service_date: Option<time::Date>,
    pub from_stop: Option<StopKey>,
    pub to_stop: Option<StopKey>,
    pub track: Option<String>,
    pub path: Vec<LatLon>,
}

impl JourneyLeg {
    pub fn is_walk(&self) -> bool {
        self.mode == LegMode::Walk
    }
    pub fn minutes(&self) -> i64 {
        ((self.end - self.start + 59) / 60).max(1)
    }
    pub fn blank(mode: LegMode, from: &str, to: &str, start: i64, end: i64) -> Self {
        Self {
            mode,
            from_name: from.into(),
            to_name: to.into(),
            start,
            end,
            scheduled_start: None,
            scheduled_end: None,
            live: false,
            cancelled: false,
            badge: None,
            badge_background: None,
            badge_foreground: None,
            headsign: None,
            operator: None,
            stops_between: 0,
            distance_metres: None,
            line: None,
            direction: None,
            trip: None,
            service_date: None,
            from_stop: None,
            to_stop: None,
            track: None,
            path: vec![],
        }
    }
}

/// A whole route from A to B.
#[derive(Clone, Debug)]
pub struct Journey {
    pub legs: Vec<JourneyLeg>,
    /// Which planner made it.
    pub source: String,
}

impl Journey {
    pub fn start(&self) -> i64 {
        self.legs.first().map(|l| l.start).unwrap_or(0)
    }
    pub fn end(&self) -> i64 {
        self.legs.last().map(|l| l.end).unwrap_or(0)
    }
    pub fn transfers(&self) -> usize {
        self.legs.iter().filter(|l| !l.is_walk()).count().saturating_sub(1)
    }
    pub fn minutes(&self) -> i64 {
        ((self.end() - self.start() + 59) / 60).max(1)
    }
    pub fn walk_only(&self) -> bool {
        self.legs.iter().all(|l| l.is_walk())
    }
    /// Two journeys on the same vehicles at the same times are the same journey.
    pub fn signature(&self) -> String {
        self.legs.iter().filter(|l| !l.is_walk()).map(|l| format!("{}_{}_{}", l.badge.as_deref().unwrap_or("null"), l.start, l.end)).collect::<Vec<_>>().join("|")
    }
}

/// Straight-line distance in metres.
pub fn distance_metres(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let r = 6_371_000.0;
    let d_lat = (lat2 - lat1).to_radians();
    let d_lon = (lon2 - lon1).to_radians();
    let a = (d_lat / 2.0).sin().powi(2) + lat1.to_radians().cos() * lat2.to_radians().cos() * (d_lon / 2.0).sin().powi(2);
    2.0 * r * a.sqrt().asin()
}

/// Decodes a Google encoded polyline with `precision` decimal places; empty for anything invalid.
pub fn decode_polyline(encoded: &str, precision: i32) -> Vec<LatLon> {
    let factor = 10f64.powi(precision);
    let b = encoded.as_bytes();
    let mut out = Vec::with_capacity(b.len() / 4);
    let mut index = 0;
    let (mut lat, mut lon) = (0i64, 0i64);
    let next = |index: &mut usize| -> Option<i64> {
        let mut result = 0i64;
        let mut shift = 0;
        loop {
            if *index >= b.len() || shift > 60 {
                return None;
            }
            let v = b[*index] as i64 - 63;
            *index += 1;
            if v < 0 {
                return None;
            }
            result |= (v & 0x1f) << shift;
            shift += 5;
            if v < 0x20 {
                break;
            }
        }
        Some(if result & 1 != 0 { !(result >> 1) } else { result >> 1 })
    };
    while index < b.len() {
        let Some(a) = next(&mut index) else { return vec![] };
        let Some(c) = next(&mut index) else { return vec![] };
        lat += a;
        lon += c;
        out.push(LatLon { lat: lat as f64 / factor, lon: lon as f64 / factor });
    }
    out
}

// ---------------------------------------------------------------- wire format

#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
struct TPlace {
    name: String,
    stop_id: Option<String>,
    lat: f64,
    lon: f64,
    arrival: Option<String>,
    departure: Option<String>,
    scheduled_departure: Option<String>,
    track: Option<String>,
    scheduled_track: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct TGeometry {
    points: String,
    precision: Option<i32>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct TLeg {
    mode: String,
    from: TPlace,
    to: TPlace,
    start_time: Option<String>,
    end_time: Option<String>,
    scheduled_start_time: Option<String>,
    scheduled_end_time: Option<String>,
    real_time: bool,
    distance: Option<f64>,
    headsign: Option<String>,
    route_color: Option<String>,
    route_text_color: Option<String>,
    agency_name: Option<String>,
    route_short_name: Option<String>,
    display_name: Option<String>,
    cancelled: Option<bool>,
    intermediate_stops: Vec<TPlace>,
    leg_geometry: Option<TGeometry>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct TItinerary {
    legs: Vec<TLeg>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct TPlan {
    itineraries: Vec<TItinerary>,
    direct: Vec<TItinerary>,
    next_page_cursor: Option<String>,
    previous_page_cursor: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct TArea {
    name: String,
    admin_level: f64,
    default: bool,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct TMatch {
    #[serde(rename = "type")]
    kind: String,
    name: String,
    id: Option<String>,
    lat: f64,
    lon: f64,
    street: Option<String>,
    house_number: Option<String>,
    zip: Option<String>,
    country: Option<String>,
    areas: Vec<TArea>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct TStopTime {
    place: TPlace,
    mode: String,
    real_time: bool,
    headsign: Option<String>,
    agency_name: Option<String>,
    route_short_name: Option<String>,
    display_name: Option<String>,
    route_color: Option<String>,
    route_text_color: Option<String>,
    trip_id: Option<String>,
    cancelled: Option<bool>,
    trip_cancelled: Option<bool>,
    trip_to: Option<TPlace>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct TStopTimes {
    stop_times: Vec<TStopTime>,
    place: Option<TPlace>,
}

// ---------------------------------------------------------------- results

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlaceKind {
    Place,
    Address,
    Street,
    Stop,
}

/// A search result for an address, a street, a shop or landmark, or a stop.
#[derive(Clone, Debug)]
pub struct PlaceResult {
    pub name: String,
    pub detail: Option<String>,
    pub lat: f64,
    pub lon: f64,
    pub kind: PlaceKind,
    /// Set for De Lijn stops, which open the stop itself.
    pub stop: Option<StopKey>,
    /// Set for other operators' stops (Transitous stop id).
    pub other_stop_id: Option<String>,
}

/// A departure at another operator's stop.
#[derive(Clone, Debug)]
pub struct OtherDeparture {
    pub departure: Departure,
    pub badge: Option<LineInfo>,
    pub operator: Option<String>,
    pub track: Option<String>,
    pub mode: LegMode,
}

/// The language Transitous should answer in: the phone's if en/nl/fr/de, else English.
pub fn phone_language() -> &'static str {
    crate::i18n::language()
}

fn base() -> String {
    crate::api::test_base().map(str::to_string).unwrap_or_else(|| format!("https://{HOST}"))
}

async fn get(path: &str, query: &[(&str, String)]) -> anyhow::Result<Vec<u8>> {
    let mut url = reqwest::Url::parse(&(base() + path))?;
    {
        let mut q = url.query_pairs_mut();
        for (n, v) in query {
            q.append_pair(n, v);
        }
    }
    let real = crate::api::test_base().is_none();
    if real && (url.scheme() != "https" || url.host_str() != Some(HOST)) {
        return fail(0, f("Blocked a request to {a0}: LijnCtrl only talks to De Lijn", &[("a0", &url.host_str().unwrap_or("?"))]));
    }
    let r = crate::api::transitous_http().get(url).header("Accept", "application/json").send().await?;
    let status = r.status().as_u16();
    let body = read_limited(r, MAX_JSON_BYTES).await?;
    if status == 429 {
        return fail(429, t("Transitous is busy right now. Try again in a moment."));
    }
    if !(200..300).contains(&status) {
        return fail(status, f("Transitous answered with error {a0}", &[("a0", &status)]));
    }
    Ok(body)
}

fn hex6(c: &Option<String>) -> Option<String> {
    c.as_deref().map(|s| s.trim_start_matches('#').to_string()).filter(|s| s.len() == 6)
}

/// De Lijn stop ids end in the six-digit stop number; its first digit is the region.
fn de_lijn_stop(id: Option<&str>) -> Option<StopKey> {
    let id = id?;
    let b = id.as_bytes();
    if b.len() < 6 {
        return None;
    }
    let tail = &id[id.len() - 6..];
    if !tail.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(StopKey::new(&tail[..1], tail))
}

fn path_of(leg: &TLeg) -> Vec<LatLon> {
    let start = LatLon { lat: leg.from.lat, lon: leg.from.lon };
    if let Some(g) = leg.leg_geometry.as_ref().filter(|g| !g.points.is_empty()) {
        let mut tried = vec![];
        for p in [g.precision, Some(6), Some(7), Some(5)].into_iter().flatten() {
            if tried.contains(&p) {
                continue;
            }
            tried.push(p);
            let pts = decode_polyline(&g.points, p);
            if pts.len() >= 2 && (start.lat == 0.0 || distance_metres(pts[0].lat, pts[0].lon, start.lat, start.lon) < 2_000.0) {
                return pts;
            }
        }
    }
    std::iter::once(&leg.from).chain(leg.intermediate_stops.iter()).chain(std::iter::once(&leg.to)).filter(|p| p.lat != 0.0 && p.lon != 0.0).map(|p| LatLon { lat: p.lat, lon: p.lon }).collect()
}

fn to_leg(l: &TLeg) -> Option<JourneyLeg> {
    let start = time::parse_rfc3339(l.start_time.as_deref()).or_else(|| time::parse_rfc3339(l.from.departure.as_deref()))?;
    let end = time::parse_rfc3339(l.end_time.as_deref()).or_else(|| time::parse_rfc3339(l.to.arrival.as_deref()))?;
    let mode = LegMode::parse(&l.mode);
    let is_de_lijn = l.agency_name.as_deref().is_some_and(|a| a.to_lowercase().contains("lijn"));
    let mut leg = JourneyLeg::blank(mode, &l.from.name, &l.to.name, start, end);
    leg.scheduled_start = time::parse_rfc3339(l.scheduled_start_time.as_deref());
    leg.scheduled_end = time::parse_rfc3339(l.scheduled_end_time.as_deref());
    leg.live = l.real_time;
    leg.cancelled = l.cancelled == Some(true);
    leg.badge = if mode == LegMode::Walk { None } else { l.route_short_name.clone().or_else(|| l.display_name.clone()).filter(|s| !s.trim().is_empty()) };
    leg.badge_background = hex6(&l.route_color);
    leg.badge_foreground = hex6(&l.route_text_color);
    leg.headsign = l.headsign.clone();
    leg.operator = l.agency_name.clone();
    leg.stops_between = l.intermediate_stops.len();
    leg.distance_metres = l.distance.map(|d| d as i64);
    if is_de_lijn {
        leg.from_stop = de_lijn_stop(l.from.stop_id.as_deref());
        leg.to_stop = de_lijn_stop(l.to.stop_id.as_deref());
    }
    leg.track = l.from.track.clone().or_else(|| l.from.scheduled_track.clone());
    leg.path = path_of(l);
    Some(leg)
}

fn to_journey(i: &TItinerary) -> Option<Journey> {
    let legs: Vec<JourneyLeg> = i.legs.iter().filter_map(to_leg).collect();
    if legs.is_empty() { None } else { Some(Journey { legs, source: SOURCE.into() }) }
}

/// Routes from `from` to `to`, leaving at or after `at` or, with `arrive_by`, arriving at or before
/// it. Routes outside the asked time are dropped and, when that leaves too few, the next window is
/// asked for. Closest to your time first.
pub async fn plan(from: PlanPoint, to: PlanPoint, at: i64, arrive_by: bool, leave_now: bool) -> anyhow::Result<Vec<Journey>> {
    let slack = if leave_now { NOW_SLACK_S } else { SLACK_S };
    let mut found: Vec<Journey> = vec![];
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut q = vec![
            ("fromPlace", format!("{},{}", from.lat, from.lon)),
            ("toPlace", format!("{},{}", to.lat, to.lon)),
            ("time", time::rfc3339(at)),
            ("arriveBy", arrive_by.to_string()),
            ("numItineraries", WANTED.to_string()),
            ("detailedTransfers", "false".into()),
            ("language", phone_language().into()),
        ];
        if let Some(c) = &cursor {
            q.push(("pageCursor", c.clone()));
        }
        let plan: TPlan = serde_json::from_slice(&get("/api/v6/plan", &q).await?)?;
        for mut j in plan.itineraries.iter().chain(plan.direct.iter()).filter_map(to_journey) {
            // Transitous calls the ends of a route given as coordinates "START" and "END": use your names.
            if let Some(l) = j.legs.first_mut().filter(|l| l.from_name == "START" || l.from_name.is_empty()) {
                l.from_name = from.name.clone();
            }
            if let Some(l) = j.legs.last_mut().filter(|l| l.to_name == "END" || l.to_name.is_empty()) {
                l.to_name = to.name.clone();
            }
            let ok = if arrive_by { j.end() <= at + slack } else { j.start() >= at - slack };
            if ok && !found.iter().any(|x| x.signature() == j.signature()) {
                found.push(j);
            }
        }
        if found.len() >= WANTED {
            break;
        }
        cursor = if arrive_by { plan.previous_page_cursor } else { plan.next_page_cursor }.filter(|c| !c.trim().is_empty());
        if cursor.is_none() {
            break;
        }
    }
    if arrive_by {
        found.sort_by(|a, b| b.end().cmp(&a.end()).then(b.start().cmp(&a.start())));
    } else {
        found.sort_by(|a, b| a.start().cmp(&b.start()).then(a.end().cmp(&b.end())));
    }
    Ok(found)
}

fn to_place(m: TMatch) -> Option<PlaceResult> {
    let town = m.areas.iter().find(|a| a.default).map(|a| a.name.clone()).or_else(|| {
        m.areas.iter().max_by(|a, b| a.admin_level.partial_cmp(&b.admin_level).unwrap_or(std::cmp::Ordering::Equal)).map(|a| a.name.clone())
    });
    let street_line = [m.street.clone(), m.house_number.clone()].into_iter().flatten().collect::<Vec<_>>().join(" ");
    let street_line = Some(street_line).filter(|s| !s.trim().is_empty());
    let zip_town = [m.zip.clone(), town.clone()].into_iter().flatten().collect::<Vec<_>>().join(" ");
    let zip_town = Some(zip_town).filter(|s| !s.trim().is_empty());
    match m.kind.to_uppercase().as_str() {
        "STOP" => {
            let id = m.id.clone().filter(|i| !i.trim().is_empty())?;
            if id.to_lowercase().contains("delijn") {
                de_lijn_stop(Some(&id)).map(|k| PlaceResult { name: m.name, detail: zip_town, lat: m.lat, lon: m.lon, kind: PlaceKind::Stop, stop: Some(k), other_stop_id: None })
            } else {
                Some(PlaceResult { name: m.name, detail: zip_town, lat: m.lat, lon: m.lon, kind: PlaceKind::Stop, stop: None, other_stop_id: Some(id) })
            }
        }
        "ADDRESS" => Some(PlaceResult {
            name: street_line.clone().unwrap_or(m.name),
            detail: zip_town,
            lat: m.lat,
            lon: m.lon,
            kind: if m.house_number.as_deref().is_none_or(|h| h.trim().is_empty()) { PlaceKind::Street } else { PlaceKind::Address },
            stop: None,
            other_stop_id: None,
        }),
        _ => {
            let name = if m.name.trim().is_empty() { street_line.clone()? } else { m.name.clone() };
            let detail = [street_line.filter(|s| *s != m.name), town].into_iter().flatten().collect::<Vec<_>>().join(", ");
            Some(PlaceResult { name, detail: Some(detail).filter(|d| !d.is_empty()), lat: m.lat, lon: m.lon, kind: PlaceKind::Place, stop: None, other_stop_id: None })
        }
    }
}

/// Addresses, streets, shops and landmarks matching `text`, limited to Belgium.
pub async fn geocode(text: String, max: usize) -> anyhow::Result<Vec<PlaceResult>> {
    let body = get("/api/v1/geocode", &[("text", text.trim().to_string()), ("numResults", (max + 4).to_string())]).await?;
    let list: Vec<TMatch> = serde_json::from_slice(&body)?;
    Ok(list
        .into_iter()
        .filter(|m| m.lat != 0.0 && m.lon != 0.0 && m.country.as_deref().is_none_or(|c| c.eq_ignore_ascii_case("BE")))
        .filter_map(to_place)
        .take(max)
        .collect())
}

/// The next departures at a stop of any operator Transitous has. Returns the stop's name as Transitous
/// knows it and the departures, soonest first.
pub async fn stop_times(stop_id: String, count: usize) -> anyhow::Result<(Option<String>, Vec<OtherDeparture>)> {
    let body = get("/api/v6/stoptimes", &[("stopId", stop_id), ("n", count.to_string()), ("language", phone_language().into())]).await?;
    let res: TStopTimes = serde_json::from_slice(&body)?;
    let mut list: Vec<OtherDeparture> = res
        .stop_times
        .iter()
        .filter_map(|st| {
            // Only departures: a train or bus that ends here has no departure time.
            let scheduled = time::parse_rfc3339(st.place.scheduled_departure.as_deref()).or_else(|| time::parse_rfc3339(st.place.departure.as_deref()))?;
            let live = if st.real_time { time::parse_rfc3339(st.place.departure.as_deref()) } else { None };
            let number = st.route_short_name.clone().or_else(|| st.display_name.clone()).filter(|s| !s.trim().is_empty());
            let cancelled = st.cancelled == Some(true) || st.trip_cancelled == Some(true);
            Some(OtherDeparture {
                departure: Departure {
                    id: format!("{}@{scheduled}", st.trip_id.as_deref().unwrap_or("")),
                    stop: None,
                    entity: None,
                    line: None,
                    direction: None,
                    trip: None,
                    service_date: None,
                    destination: st.headsign.clone().filter(|h| !h.trim().is_empty()).or_else(|| st.trip_to.as_ref().map(|p| p.name.clone())).unwrap_or_default(),
                    vias: vec![],
                    scheduled,
                    predicted: live,
                    cancelled,
                    live: st.real_time && !cancelled,
                },
                badge: number.map(|n| LineInfo::plain(&n, hex6(&st.route_text_color), hex6(&st.route_color))),
                operator: st.agency_name.clone().filter(|a| !a.trim().is_empty()),
                track: st.place.track.clone().or_else(|| st.place.scheduled_track.clone()),
                mode: LegMode::parse(&st.mode),
            })
        })
        .collect();
    list.sort_by_key(|o| o.departure.time());
    // Ids must be unique: a repeat gets "#2", "#3", …
    let mut used = std::collections::HashSet::new();
    for o in &mut list {
        let base = o.departure.id.clone();
        let mut n = 1;
        while !used.insert(o.departure.id.clone()) {
            n += 1;
            o.departure.id = format!("{base}#{n}");
        }
    }
    Ok((res.place.map(|p| p.name).filter(|n| !n.trim().is_empty()), list))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polyline() {
        let p = decode_polyline("_p~iF~ps|U_ulLnnqC_mqNvxq`@", 5);
        assert_eq!(p.len(), 3);
        assert!((p[0].lat - 38.5).abs() < 1e-9 && (p[0].lon + 120.2).abs() < 1e-9);
        assert!(decode_polyline("~", 5).is_empty());
    }

    #[test]
    fn stops() {
        assert_eq!(de_lijn_stop(Some("delijn_200553")), Some(StopKey::new("2", "200553")));
        assert_eq!(de_lijn_stop(Some("x12345")), None);
    }
}
