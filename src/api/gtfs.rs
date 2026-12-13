// SPDX-License-Identifier: GPL-3.0-only
//! Live positions of De Lijn buses and trams (GtfsRealtime.kt, LiveVehicles.kt), from De Lijn's GTFS
//! Realtime feed: a separate free subscription on data.delijn.be with its own key. Reads the compact
//! protobuf (or JSON) feed itself; only the fields LijnCtrl uses are read.
//!
//! The feed names trips by De Lijn's GTFS ids, not the ids the rest of the API uses, so a trip is
//! found by what both agree on: the stop numbers it's heading to and when it's expected there.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::api::{check_host, fail, read_limited, test_base, MAX_FEED_BYTES, MAX_FEED_UNPACKED_BYTES};
use crate::i18n::{f, t};

#[derive(Clone, Debug)]
pub struct RtStopTime {
    pub stop_id: String,
    pub time: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct RtTrip {
    pub trip_id: String,
    pub vehicle_id: Option<String>,
    pub stops: Vec<RtStopTime>,
}

#[derive(Clone, Debug)]
pub struct RtVehicle {
    pub vehicle_id: Option<String>,
    pub trip_id: Option<String>,
    pub lat: f64,
    pub lon: f64,
    pub bearing: Option<f32>,
    pub timestamp: Option<i64>,
    /// GTFS Realtime OccupancyStatus (0 EMPTY … 8 NOT_BOARDABLE).
    pub occupancy: Option<i32>,
}

#[derive(Clone, Debug)]
pub struct RtText {
    pub language: Option<String>,
    pub text: String,
}

/// A service alert: what it says, what it's about and when it applies.
#[derive(Clone, Debug)]
pub struct RtAlert {
    pub id: Option<String>,
    pub header: Vec<RtText>,
    pub description: Vec<RtText>,
    pub stops: Vec<String>,
    pub periods: Vec<(Option<i64>, Option<i64>)>,
}

impl RtAlert {
    pub fn active_at(&self, now: i64) -> bool {
        self.periods.is_empty() || self.periods.iter().any(|(a, b)| a.is_none_or(|a| a <= now) && b.is_none_or(|b| now < b))
    }
}

#[derive(Clone, Debug, Default)]
pub struct RtFeed {
    pub trips: Vec<RtTrip>,
    pub vehicles: Vec<RtVehicle>,
    pub alerts: Vec<RtAlert>,
}

impl RtFeed {
    pub fn entity_count(&self) -> usize {
        self.trips.len() + self.vehicles.len()
    }
}

// ---------------------------------------------------------------- protobuf

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
    end: usize,
}

type R<T> = Result<T, ()>;

impl<'a> Reader<'a> {
    fn more(&self) -> bool {
        self.pos < self.end
    }
    fn varint(&mut self) -> R<u64> {
        let mut result = 0u64;
        let mut shift = 0;
        loop {
            if self.pos >= self.end || shift > 63 {
                return Err(());
            }
            let b = self.buf[self.pos];
            self.pos += 1;
            result |= ((b & 0x7f) as u64) << shift;
            if b & 0x80 == 0 {
                return Ok(result);
            }
            shift += 7;
        }
    }
    fn fixed32(&mut self) -> R<u32> {
        if self.pos + 4 > self.end {
            return Err(());
        }
        let v = u32::from_le_bytes([self.buf[self.pos], self.buf[self.pos + 1], self.buf[self.pos + 2], self.buf[self.pos + 3]]);
        self.pos += 4;
        Ok(v)
    }
    fn sub(&mut self) -> R<Reader<'a>> {
        let l = self.varint()?;
        if l > (self.end - self.pos) as u64 {
            return Err(());
        }
        let r = Reader { buf: self.buf, pos: self.pos, end: self.pos + l as usize };
        self.pos += l as usize;
        Ok(r)
    }
    fn string(&mut self) -> R<String> {
        let r = self.sub()?;
        Ok(String::from_utf8_lossy(&r.buf[r.pos..r.end]).into_owned())
    }
    fn skip(&mut self, wire: u64) -> R<()> {
        match wire {
            0 => self.varint().map(|_| ()),
            1 => {
                if self.pos + 8 > self.end {
                    return Err(());
                }
                self.pos += 8;
                Ok(())
            }
            2 => self.sub().map(|_| ()),
            5 => self.fixed32().map(|_| ()),
            _ => Err(()),
        }
    }
    fn tag(&mut self) -> R<(u64, u64)> {
        let t = self.varint()?;
        Ok((t >> 3, t & 7))
    }
}

fn parse_proto(bytes: &[u8]) -> R<RtFeed> {
    let mut r = Reader { buf: bytes, pos: 0, end: bytes.len() };
    let mut feed = RtFeed::default();
    while r.more() {
        let (f, w) = r.tag()?;
        if f == 2 && w == 2 {
            entity(&mut r.sub()?, &mut feed)?;
        } else {
            r.skip(w)?;
        }
    }
    Ok(feed)
}

/// FeedEntity: id (1), trip_update (3), vehicle (4), alert (5).
fn entity(r: &mut Reader, feed: &mut RtFeed) -> R<()> {
    let mut id = None;
    let mut alert = None;
    while r.more() {
        let (f, w) = r.tag()?;
        match (f, w) {
            (1, 2) => id = Some(r.string()?),
            (3, 2) => {
                if let Some(t) = trip_update(&mut r.sub()?)? {
                    feed.trips.push(t);
                }
            }
            (4, 2) => {
                if let Some(v) = vehicle_position(&mut r.sub()?)? {
                    feed.vehicles.push(v);
                }
            }
            (5, 2) => alert = Some(r.sub()?),
            _ => r.skip(w)?,
        }
    }
    if let Some(mut a) = alert {
        if let Some(a) = parse_alert(&mut a, id)? {
            feed.alerts.push(a);
        }
    }
    Ok(())
}

/// TranslatedString: translation (1) = { text (1), language (2) }.
fn translated(r: &mut Reader) -> R<Vec<RtText>> {
    let mut out = vec![];
    while r.more() {
        let (f, w) = r.tag()?;
        if f == 1 && w == 2 {
            let mut t = r.sub()?;
            let (mut text, mut lang) = (None, None);
            while t.more() {
                let (tf, tw) = t.tag()?;
                match (tf, tw) {
                    (1, 2) => text = Some(t.string()?),
                    (2, 2) => lang = Some(t.string()?),
                    _ => t.skip(tw)?,
                }
            }
            if let Some(text) = text.filter(|s| !s.trim().is_empty()) {
                out.push(RtText { language: lang, text });
            }
        } else {
            r.skip(w)?;
        }
    }
    Ok(out)
}

/// Alert: active_period (1), impact_period (3), informed_entity (5) { stop_id (5) }, header (10), description (11).
fn parse_alert(r: &mut Reader, id: Option<String>) -> R<Option<RtAlert>> {
    let mut a = RtAlert { id, header: vec![], description: vec![], stops: vec![], periods: vec![] };
    while r.more() {
        let (f, w) = r.tag()?;
        match (f, w) {
            (1, 2) | (3, 2) => {
                let mut t = r.sub()?;
                let (mut s, mut e) = (None, None);
                while t.more() {
                    let (tf, tw) = t.tag()?;
                    match (tf, tw) {
                        (1, 0) => s = Some(t.varint()? as i64),
                        (2, 0) => e = Some(t.varint()? as i64),
                        _ => t.skip(tw)?,
                    }
                }
                a.periods.push((s, e));
            }
            (5, 2) => {
                let mut e = r.sub()?;
                while e.more() {
                    let (ef, ew) = e.tag()?;
                    if ef == 5 && ew == 2 {
                        a.stops.push(e.string()?);
                    } else {
                        e.skip(ew)?;
                    }
                }
            }
            (10, 2) => a.header.extend(translated(&mut r.sub()?)?),
            (11, 2) => a.description.extend(translated(&mut r.sub()?)?),
            _ => r.skip(w)?,
        }
    }
    Ok(if a.header.is_empty() && a.description.is_empty() { None } else { Some(a) })
}

/// TripDescriptor: trip_id (1).
fn trip_id(r: &mut Reader) -> R<Option<String>> {
    let mut id = None;
    while r.more() {
        let (f, w) = r.tag()?;
        if f == 1 && w == 2 {
            id = Some(r.string()?);
        } else {
            r.skip(w)?;
        }
    }
    Ok(id)
}

/// VehicleDescriptor: id (1).
fn vehicle_id(r: &mut Reader) -> R<Option<String>> {
    trip_id(r)
}

/// StopTimeEvent: time (2).
fn event_time(r: &mut Reader) -> R<Option<i64>> {
    let mut t = None;
    while r.more() {
        let (f, w) = r.tag()?;
        if f == 2 && w == 0 {
            t = Some(r.varint()? as i64);
        } else {
            r.skip(w)?;
        }
    }
    Ok(t)
}

fn trip_update(r: &mut Reader) -> R<Option<RtTrip>> {
    let (mut trip, mut vehicle) = (None, None);
    let mut stops = vec![];
    while r.more() {
        let (f, w) = r.tag()?;
        match (f, w) {
            (1, 2) => trip = trip_id(&mut r.sub()?)?,
            (2, 2) => {
                let mut s = r.sub()?;
                let (mut stop, mut arr, mut dep) = (None, None, None);
                while s.more() {
                    let (sf, sw) = s.tag()?;
                    match (sf, sw) {
                        (2, 2) => arr = event_time(&mut s.sub()?)?,
                        (3, 2) => dep = event_time(&mut s.sub()?)?,
                        (4, 2) => stop = Some(s.string()?),
                        _ => s.skip(sw)?,
                    }
                }
                if let Some(stop) = stop {
                    stops.push(RtStopTime { stop_id: stop, time: dep.or(arr) });
                }
            }
            (3, 2) => vehicle = vehicle_id(&mut r.sub()?)?,
            _ => r.skip(w)?,
        }
    }
    Ok(trip.map(|trip_id| RtTrip { trip_id, vehicle_id: vehicle, stops }))
}

fn vehicle_position(r: &mut Reader) -> R<Option<RtVehicle>> {
    let (mut trip, mut vehicle, mut lat, mut lon, mut bearing, mut ts, mut occ) = (None, None, None, None, None, None, None);
    while r.more() {
        let (f, w) = r.tag()?;
        match (f, w) {
            (9, 0) => occ = Some(r.varint()? as i32),
            (1, 2) => trip = trip_id(&mut r.sub()?)?,
            (2, 2) => {
                let mut p = r.sub()?;
                while p.more() {
                    let (pf, pw) = p.tag()?;
                    match (pf, pw) {
                        (1, 5) => lat = Some(f32::from_bits(p.fixed32()?) as f64),
                        (2, 5) => lon = Some(f32::from_bits(p.fixed32()?) as f64),
                        (3, 5) => bearing = Some(f32::from_bits(p.fixed32()?)),
                        _ => p.skip(pw)?,
                    }
                }
            }
            (5, 0) => ts = Some(r.varint()? as i64),
            (8, 2) => vehicle = vehicle_id(&mut r.sub()?)?,
            _ => r.skip(w)?,
        }
    }
    let (Some(lat), Some(lon)) = (lat, lon) else { return Ok(None) };
    if lat == 0.0 && lon == 0.0 {
        return Ok(None);
    }
    Ok(Some(RtVehicle { vehicle_id: vehicle, trip_id: trip, lat, lon, bearing, timestamp: ts, occupancy: occ }))
}

// ---------------------------------------------------------------- JSON (same structure, camelCase)

const OCCUPANCY: [&str; 9] = ["EMPTY", "MANY_SEATS_AVAILABLE", "FEW_SEATS_AVAILABLE", "STANDING_ROOM_ONLY", "CRUSHED_STANDING_ROOM_ONLY", "FULL", "NOT_ACCEPTING_PASSENGERS", "NO_DATA_AVAILABLE", "NOT_BOARDABLE"];

fn parse_json(text: &[u8]) -> RtFeed {
    use serde_json::Value;
    let Ok(root) = serde_json::from_slice::<Value>(text) else { return RtFeed::default() };
    let s = |v: &Value| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    let n = |v: &Value| match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    };
    let arr = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mut feed = RtFeed::default();
    for e in arr(&root["entity"]) {
        if let Some(tu) = e.get("tripUpdate") {
            if let Some(id) = s(&tu["trip"]["tripId"]) {
                let stops = arr(&tu["stopTimeUpdate"])
                    .iter()
                    .filter_map(|so| Some(RtStopTime { stop_id: s(&so["stopId"])?, time: n(&so["departure"]["time"]).or_else(|| n(&so["arrival"]["time"])).map(|x| x as i64) }))
                    .collect();
                feed.trips.push(RtTrip { trip_id: id, vehicle_id: s(&tu["vehicle"]["id"]), stops });
            }
        }
        if let Some(v) = e.get("vehicle") {
            let p = &v["position"];
            if let (Some(lat), Some(lon)) = (n(&p["latitude"]), n(&p["longitude"])) {
                let occ = match &v["occupancyStatus"] {
                    Value::Number(x) => x.as_i64().map(|x| x as i32),
                    Value::String(x) => OCCUPANCY.iter().position(|o| o == x).map(|i| i as i32),
                    _ => None,
                };
                feed.vehicles.push(RtVehicle {
                    vehicle_id: s(&v["vehicle"]["id"]),
                    trip_id: s(&v["trip"]["tripId"]),
                    lat,
                    lon,
                    bearing: n(&p["bearing"]).map(|b| b as f32),
                    timestamp: n(&v["timestamp"]).map(|x| x as i64),
                    occupancy: occ,
                });
            }
        }
        if let Some(a) = e.get("alert") {
            let texts = |x: &Value| -> Vec<RtText> {
                arr(&x["translation"]).iter().filter_map(|t| s(&t["text"]).filter(|x| !x.trim().is_empty()).map(|text| RtText { language: s(&t["language"]), text })).collect()
            };
            let header = texts(&a["headerText"]);
            let description = texts(&a["descriptionText"]);
            if header.is_empty() && description.is_empty() {
                continue;
            }
            let periods = arr(&a["activePeriod"]).iter().chain(arr(&a["impactPeriod"]).iter()).map(|p| (n(&p["start"]).map(|x| x as i64), n(&p["end"]).map(|x| x as i64))).collect();
            feed.alerts.push(RtAlert { id: s(&e["id"]), header, description, stops: arr(&a["informedEntity"]).iter().filter_map(|x| s(&x["stopId"])).collect(), periods });
        }
    }
    feed
}

/// Reads the feed: gzip is unpacked (with a limit), JSON or protobuf.
pub fn parse(raw: &[u8]) -> anyhow::Result<RtFeed> {
    let unpacked;
    let bytes: &[u8] = if raw.len() > 2 && raw[0] == 0x1f && raw[1] == 0x8b {
        use std::io::Read;
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(raw).take(MAX_FEED_UNPACKED_BYTES as u64 + 1).read_to_end(&mut out)?;
        if out.len() > MAX_FEED_UNPACKED_BYTES {
            anyhow::bail!("feed too large");
        }
        unpacked = out;
        &unpacked
    } else {
        raw
    };
    if bytes.iter().find(|b| !b" \n\r\t".contains(b)) == Some(&b'{') {
        return Ok(parse_json(bytes));
    }
    parse_proto(bytes).map_err(|_| anyhow::anyhow!("bad feed"))
}

// ---------------------------------------------------------------- live vehicles

/// A trip the app wants the vehicle of: the stops it calls at with the time it's expected there, and
/// De Lijn's trip number as a hint.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveTarget {
    pub stops: HashMap<String, i64>,
    pub trip_number: Option<String>,
}

/// A vehicle found for a target: where it is now.
#[derive(Clone, Debug)]
pub struct LiveFix {
    pub vehicle_id: Option<String>,
    pub lat: f64,
    pub lon: f64,
    pub bearing: Option<f32>,
    pub reported_at: Option<i64>,
    pub occupancy: Option<i32>,
}

/// The feed is downloaded at most this often.
pub const MIN_AGE_MS: i64 = 12_000;
pub const REFRESH_MS: i64 = 12_000;
pub const FAST_MS: i64 = 3_000;
pub const REPORT_MS: i64 = 15_000;
const REPORT_MARGIN_MS: i64 = 1_000;
pub const RELOCATE_MS: i64 = 45_000;
const TOLERANCE_S: i64 = 8 * 60;
pub const PORTAL_URL: &str = "https://data.delijn.be/";

static CACHE: Mutex<Option<(i64, std::sync::Arc<RtFeed>)>> = Mutex::new(None);
static FETCH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// Whether De Lijn answers a request for one vehicle with just that vehicle. None until tried.
static FILTER_WORKS: Mutex<Option<bool>> = Mutex::new(None);

pub fn has_key() -> bool {
    crate::data::apikey::gtfs_current().is_some()
}

async fn download(key: &str, query: &[(&str, &str)]) -> anyhow::Result<RtFeed> {
    let base = test_base().map(str::to_string).unwrap_or_else(|| format!("https://{}", crate::api::delijn::HOST));
    let mut url = reqwest::Url::parse(&format!("{base}/gtfs/v3/realtime"))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("position", "true");
        for (n, v) in query {
            q.append_pair(n, v);
        }
    }
    check_host(&url, crate::api::delijn::HOST)?;
    let r = crate::api::delijn_http().get(url).header("Ocp-Apim-Subscription-Key", key).send().await?;
    let status = r.status().as_u16();
    let body = read_limited(r, MAX_FEED_BYTES).await?;
    match status {
        401 | 403 => return fail(status, t("De Lijn refused this GTFS Realtime key. Check that it's the key of an active GTFS Realtime subscription.")),
        429 => return fail(429, t("De Lijn's live feed is busy. Trying again shortly.")),
        200..=299 => {}
        _ => return fail(status, f("De Lijn's live feed answered with error {a0}", &[("a0", &status)])),
    }
    tokio::task::spawn_blocking(move || parse(&body)).await?
}

/// The whole feed, downloaded again only when the copy in memory is older than MIN_AGE_MS.
pub async fn feed() -> anyhow::Result<Option<std::sync::Arc<RtFeed>>> {
    let Some(k) = crate::data::apikey::gtfs_current() else { return Ok(None) };
    let _g = FETCH.lock().await;
    let now = crate::time::now_ms();
    if let Some((at, f)) = CACHE.lock().unwrap().as_ref() {
        if now - at < MIN_AGE_MS {
            return Ok(Some(f.clone()));
        }
    }
    let f = std::sync::Arc::new(download(&k, &[]).await?);
    *CACHE.lock().unwrap() = Some((crate::time::now_ms(), f.clone()));
    Ok(Some(f))
}

/// Checks a key without downloading the whole feed (asks for a trip that doesn't exist).
pub async fn check(key: String) -> anyhow::Result<()> {
    download(key.trim(), &[("tripid", "lijnctrl-check")]).await.map(|_| ())
}

/// A vehicle can be asked for on its own, so it can be followed closely without big downloads.
pub fn can_follow_fast() -> bool {
    *FILTER_WORKS.lock().unwrap() != Some(false)
}

fn find(feed: &RtFeed, vehicle: &str) -> Option<LiveFix> {
    feed.vehicles.iter().find(|v| v.vehicle_id.as_deref() == Some(vehicle)).map(fix_of)
}

fn fix_of(v: &RtVehicle) -> LiveFix {
    LiveFix { vehicle_id: v.vehicle_id.clone(), lat: v.lat, lon: v.lon, bearing: v.bearing, reported_at: v.timestamp, occupancy: v.occupancy }
}

/// The latest position of one vehicle, asked for on its own when De Lijn allows that.
pub async fn follow(vehicle: String) -> anyhow::Result<Option<LiveFix>> {
    let Some(k) = crate::data::apikey::gtfs_current() else { return Ok(None) };
    if *FILTER_WORKS.lock().unwrap() == Some(false) {
        return Ok(feed().await?.and_then(|f| find(&f, &vehicle)));
    }
    let f = download(&k, &[("vehicleid", &vehicle)]).await?;
    if f.entity_count() > 10 {
        // The filter was ignored and this is the whole feed: keep it and stop asking per vehicle.
        *FILTER_WORKS.lock().unwrap() = Some(false);
        let found = find(&f, &vehicle);
        *CACHE.lock().unwrap() = Some((crate::time::now_ms(), std::sync::Arc::new(f)));
        return Ok(found);
    }
    *FILTER_WORKS.lock().unwrap() = Some(true);
    Ok(find(&f, &vehicle))
}

/// The live trip that fits `t` best: the most of its stops expected within TOLERANCE_S, the closest
/// times breaking ties; a matching trip number (the GTFS id's third part) helps.
fn best_match<'a>(trips: &'a [RtTrip], t: &LiveTarget) -> Option<&'a RtTrip> {
    if t.stops.is_empty() {
        return None;
    }
    let mut best = None;
    let mut best_score = 0.0;
    for trip in trips {
        let (mut hits, mut diff) = (0i64, 0i64);
        for s in &trip.stops {
            let (Some(want), Some(time)) = (t.stops.get(&s.stop_id), s.time) else { continue };
            let d = (time - want).abs();
            if d <= TOLERANCE_S {
                hits += 1;
                diff += d;
            }
        }
        if hits == 0 {
            continue;
        }
        let hint = t.trip_number.as_ref().is_some_and(|n| trip.trip_id.split('_').nth(2) == Some(n.as_str()));
        let score = hits as f64 + if hint { 2.0 } else { 0.0 } - diff as f64 / (hits as f64 * TOLERANCE_S as f64 * 10.0);
        if score > best_score {
            best_score = score;
            best = Some(trip);
        }
    }
    best
}

/// Finds the vehicles running `targets` (None where none is found), from one download of the feed.
pub async fn locate(targets: Vec<LiveTarget>) -> anyhow::Result<Vec<Option<LiveFix>>> {
    let Some(feed) = feed().await? else { return Ok(targets.iter().map(|_| None).collect()) };
    Ok(tokio::task::spawn_blocking(move || {
        let by_trip: HashMap<&str, &RtVehicle> = feed.vehicles.iter().filter_map(|v| v.trip_id.as_deref().map(|t| (t, v))).collect();
        let by_vehicle: HashMap<&str, &RtVehicle> = feed.vehicles.iter().filter_map(|v| v.vehicle_id.as_deref().map(|t| (t, v))).collect();
        targets
            .iter()
            .map(|t| {
                let trip = best_match(&feed.trips, t)?;
                let v = by_trip.get(trip.trip_id.as_str()).or_else(|| trip.vehicle_id.as_deref().and_then(|id| by_vehicle.get(id)))?;
                let mut fix = fix_of(v);
                fix.vehicle_id = v.vehicle_id.clone().or_else(|| trip.vehicle_id.clone());
                Some(fix)
            })
            .collect()
    })
    .await?)
}

/// Service alerts in the live feed that apply now and name `stop_number`.
pub async fn alerts_at(stop_number: String) -> anyhow::Result<Vec<RtAlert>> {
    let Some(feed) = feed().await? else { return Ok(vec![]) };
    let now = crate::time::now();
    let mut seen = std::collections::HashSet::new();
    Ok(feed
        .alerts
        .iter()
        .filter(|a| a.stops.contains(&stop_number) && a.active_at(now))
        .filter(|a| seen.insert(a.id.clone().or_else(|| a.header.first().map(|h| h.text.clone()))))
        .cloned()
        .collect())
}

/// How long to wait before asking for the followed vehicles again: until the oldest report is due
/// to be replaced, at least FAST_MS, never longer than `max_ms`.
pub fn follow_delay_ms(reported_at: &[Option<i64>], now_ms: i64, max_ms: i64) -> i64 {
    if max_ms <= FAST_MS || reported_at.is_empty() {
        return FAST_MS;
    }
    let oldest = reported_at.iter().map(|r| r.map(|s| s * 1000).unwrap_or(0)).min().unwrap_or(0);
    (oldest + REPORT_MS + REPORT_MARGIN_MS - now_ms).clamp(FAST_MS, max_ms)
}

/// How full a vehicle is, in words.
pub fn occupancy_label(status: Option<i32>) -> Option<&'static str> {
    Some(match status? {
        0 => t("Empty"),
        1 => t("Many seats free"),
        2 => t("Few seats free"),
        3 => t("Standing room only"),
        4 => t("Very crowded"),
        5 => t("Full"),
        6 | 8 => t("Not taking passengers"),
        _ => return None,
    })
}

/// The text in the chosen message language (De Lijn's names: engels, nederlands, …), else Dutch, else the first.
pub fn pick_text(texts: &[RtText], language: &str) -> Option<String> {
    let want = match language {
        "nederlands" => "nl",
        "frans" => "fr",
        "duits" => "de",
        _ => "en",
    };
    let of = |code: &str| texts.iter().find(|t| t.language.as_deref().is_some_and(|l| l.to_lowercase().starts_with(code)));
    of(want).or_else(|| of("nl")).or_else(|| texts.first()).map(|t| t.text.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proto_vehicle() {
        // FeedMessage { entity { id "1" vehicle { trip { trip_id "a_b_7" } position { lat 51 lon 4 } timestamp 5 } } }
        let mut pos = vec![0x0d];
        pos.extend(51f32.to_bits().to_le_bytes());
        pos.push(0x15);
        pos.extend(4f32.to_bits().to_le_bytes());
        let trip = [0x0a, 5, b'a', b'_', b'b', b'_', b'7'];
        let mut veh = vec![0x0a, trip.len() as u8];
        veh.extend(trip);
        veh.push(0x12);
        veh.push(pos.len() as u8);
        veh.extend(&pos);
        veh.extend([0x28, 5]);
        let mut ent = vec![0x0a, 1, b'1', 0x22, veh.len() as u8];
        ent.extend(&veh);
        let mut msg = vec![0x12, ent.len() as u8];
        msg.extend(&ent);
        let f = parse(&msg).unwrap();
        assert_eq!(f.vehicles.len(), 1);
        assert_eq!(f.vehicles[0].trip_id.as_deref(), Some("a_b_7"));
        assert!((f.vehicles[0].lat - 51.0).abs() < 1e-6);
        assert!(parse(&[0x12, 0xff]).is_err());
    }
}
