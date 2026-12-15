// SPDX-License-Identifier: GPL-3.0-only
//! The De Lijn Open Data API (DeLijnApi.kt, Models.kt). One subscription key covers the Core API
//! (stops, lines, real-time departures, disruptions) and the Search API. Only api.delijn.be is ever
//! contacted, over HTTPS.
//!
//! Quirks of the live API, handled here: the Search API swaps latitude and longitude in stop
//! coordinates; identifiers come as numbers or strings; error bodies are {"code","boodschap"} from
//! the backend or {"statusCode","message"} from the gateway.

use serde::Deserialize;

use crate::api::lenient;
use crate::api::{fail, read_limited, seg, test_base, MAX_JSON_BYTES};
use crate::i18n::{f, t};
use crate::time::Date;

pub const HOST: &str = "api.delijn.be";
const CORE: &str = "/DLKernOpenData/api/v1";
const SEARCH: &str = "/DLZoekOpenData/v1";

/// One stop: entity number + stop number.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StopKey {
    pub entity: String,
    pub number: String,
}

impl StopKey {
    pub fn new(entity: impl Into<String>, number: impl Into<String>) -> Self {
        Self { entity: entity.into(), number: number.into() }
    }
}

impl std::fmt::Display for StopKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}_{}", self.entity, self.number)
    }
}

/// One line: entity number + the API's internal line number (not the number on the bus).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LineKey {
    pub entity: String,
    pub line: String,
}

impl LineKey {
    pub fn new(entity: impl Into<String>, line: impl Into<String>) -> Self {
        Self { entity: entity.into(), line: line.into() }
    }
    pub fn parse(s: &str) -> Option<Self> {
        let (e, l) = s.split_once('_')?;
        Some(Self::new(e, l))
    }
}

impl std::fmt::Display for LineKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}_{}", self.entity, self.line)
    }
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub struct GeoCoordinate {
    #[serde(default, deserialize_with = "lenient::num")]
    pub latitude: Option<f64>,
    #[serde(default, deserialize_with = "lenient::num")]
    pub longitude: Option<f64>,
}

impl GeoCoordinate {
    /// The position, when there is a real one.
    pub fn point(&self) -> Option<(f64, f64)> {
        let (a, b) = (self.latitude?, self.longitude?);
        if a == 0.0 && b == 0.0 { None } else { Some((a, b)) }
    }
    /// In Flanders the latitude (~51) is always larger than the longitude (~2-6), so a swap is easy to spot.
    fn fixed(self) -> Self {
        match (self.latitude, self.longitude) {
            (Some(a), Some(b)) if a < b => Self { latitude: Some(b), longitude: Some(a) },
            _ => self,
        }
    }
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiLink {
    #[serde(default, deserialize_with = "lenient::opt")]
    pub url: Option<String>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiStop {
    #[serde(rename = "entiteitnummer", default, deserialize_with = "lenient::s")]
    pub entity: String,
    #[serde(rename = "haltenummer", default, deserialize_with = "lenient::s")]
    pub number: String,
    #[serde(rename = "omschrijving", default, deserialize_with = "lenient::opt")]
    pub name: Option<String>,
    #[serde(rename = "omschrijvingLang", default, deserialize_with = "lenient::opt")]
    pub long_name: Option<String>,
    #[serde(rename = "omschrijvingGemeente", default, deserialize_with = "lenient::opt")]
    pub municipality: Option<String>,
    #[serde(rename = "geoCoordinaat", default, deserialize_with = "lenient::obj")]
    pub coordinate: Option<GeoCoordinate>,
    #[serde(rename = "halteToegankelijkheden", default, deserialize_with = "lenient::strings")]
    pub accessibility: Vec<String>,
}

impl ApiStop {
    pub fn key(&self) -> StopKey {
        StopKey::new(self.entity.clone(), self.number.clone())
    }
    pub fn point(&self) -> Option<(f64, f64)> {
        self.coordinate.as_ref().and_then(|c| c.point())
    }
}

#[derive(Deserialize, Default)]
struct StopList {
    #[serde(rename = "haltes", default, deserialize_with = "lenient::list")]
    stops: Vec<ApiStop>,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct StopSearchResponse {
    #[serde(rename = "aantalHits", default, deserialize_with = "lenient::num")]
    total: Option<f64>,
    #[serde(rename = "haltes", default, deserialize_with = "lenient::list")]
    pub stops: Vec<ApiStop>,
}

impl StopSearchResponse {
    pub fn total(&self) -> usize {
        self.total.unwrap_or(0.0) as usize
    }
    pub fn of(stops: Vec<ApiStop>) -> Self {
        Self { total: Some(stops.len() as f64), stops }
    }
}

/// A stop near a coordinate. Its entity number is only in its links.
#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiNearbyStop {
    /// Operator of the stop; De Lijn's own stops are "DELIJN".
    #[serde(rename = "type", default, deserialize_with = "lenient::opt")]
    pub kind: Option<String>,
    #[serde(default, deserialize_with = "lenient::s")]
    pub id: String,
    #[serde(rename = "naam", default, deserialize_with = "lenient::opt")]
    pub name: Option<String>,
    #[serde(rename = "afstand", default, deserialize_with = "lenient::num")]
    pub distance: Option<f64>,
    #[serde(rename = "geoCoordinaat", default, deserialize_with = "lenient::obj")]
    pub coordinate: Option<GeoCoordinate>,
    #[serde(default, deserialize_with = "lenient::list")]
    pub links: Vec<ApiLink>,
}

impl ApiNearbyStop {
    /// The entity number, read from its links (…/haltes/{entity}/{stop}/…), else the stop number's first digit.
    pub fn entity(&self) -> String {
        for l in &self.links {
            if let Some(u) = &l.url {
                if let Some(i) = u.find("/haltes/") {
                    let rest = &u[i + 8..];
                    let e: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                    if !e.is_empty() && rest[e.len()..].starts_with('/') {
                        return e;
                    }
                }
            }
        }
        self.id.chars().take(1).collect()
    }
    pub fn key(&self) -> StopKey {
        StopKey::new(self.entity(), self.id.clone())
    }
    pub fn is_de_lijn(&self) -> bool {
        self.kind.as_deref().is_none_or(|k| k.eq_ignore_ascii_case("DELIJN"))
    }
    pub fn metres(&self) -> Option<i64> {
        self.distance.map(|d| d.round() as i64)
    }
}

#[derive(Deserialize, Default)]
pub struct NearbyResponse {
    #[serde(rename = "haltes", default, deserialize_with = "lenient::list")]
    pub stops: Vec<ApiNearbyStop>,
}

/// A bus or tram passing a stop. Times are local (Europe/Brussels) without an offset.
#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiPassage {
    #[serde(rename = "doorkomstId", default, deserialize_with = "lenient::opt")]
    pub id: Option<String>,
    #[serde(rename = "haltenummer", default, deserialize_with = "lenient::opt")]
    pub stop_number: Option<String>,
    #[serde(rename = "entiteitnummer", default, deserialize_with = "lenient::opt")]
    pub entity: Option<String>,
    #[serde(rename = "lijnnummer", default, deserialize_with = "lenient::opt")]
    pub line: Option<String>,
    #[serde(rename = "richting", default, deserialize_with = "lenient::opt")]
    pub direction: Option<String>,
    #[serde(rename = "ritnummer", default, deserialize_with = "lenient::opt")]
    pub trip: Option<String>,
    #[serde(rename = "bestemming", default, deserialize_with = "lenient::opt")]
    pub destination: Option<String>,
    #[serde(rename = "plaatsBestemming", default, deserialize_with = "lenient::opt")]
    pub place_destination: Option<String>,
    #[serde(default, deserialize_with = "lenient::strings")]
    pub vias: Vec<String>,
    #[serde(rename = "bestemmingKort", default, deserialize_with = "lenient::opt")]
    pub destination_short: Option<String>,
    #[serde(rename = "dienstregelingTijdstip", default, deserialize_with = "lenient::opt")]
    pub scheduled: Option<String>,
    #[serde(rename = "real-timeTijdstip", default, deserialize_with = "lenient::opt")]
    pub realtime: Option<String>,
    #[serde(rename = "predictionStatussen", default, deserialize_with = "lenient::strings")]
    pub statuses: Vec<String>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiStopPassages {
    #[serde(rename = "haltenummer", default, deserialize_with = "lenient::opt")]
    pub stop: Option<String>,
    #[serde(rename = "doorkomsten", default, deserialize_with = "lenient::list")]
    pub passages: Vec<ApiPassage>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiStopSchedule {
    #[serde(rename = "halteDoorkomsten", default, deserialize_with = "lenient::list")]
    pub stops: Vec<ApiStopPassages>,
}

#[derive(Deserialize, Default)]
struct StopScheduleList {
    #[serde(rename = "halteDoorkomstenLijst", default, deserialize_with = "lenient::list")]
    schedules: Vec<ApiStopSchedule>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiLine {
    #[serde(rename = "entiteitnummer", default, deserialize_with = "lenient::s")]
    pub entity: String,
    #[serde(rename = "lijnnummer", default, deserialize_with = "lenient::s")]
    pub line: String,
    #[serde(rename = "lijnnummerPubliek", default, deserialize_with = "lenient::opt")]
    pub public_number: Option<String>,
    #[serde(rename = "omschrijving", default, deserialize_with = "lenient::opt")]
    pub description: Option<String>,
    #[serde(rename = "vervoertype", default, deserialize_with = "lenient::opt")]
    pub transport_type: Option<String>,
}

#[derive(Deserialize, Default)]
struct LineList {
    #[serde(rename = "lijnen", default, deserialize_with = "lenient::list")]
    lines: Vec<ApiLine>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ColorCode {
    #[serde(default, deserialize_with = "lenient::opt")]
    pub code: Option<String>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiLineColorCodes {
    #[serde(rename = "voorgrond", default, deserialize_with = "lenient::obj")]
    pub foreground: Option<ColorCode>,
    #[serde(rename = "achtergrond", default, deserialize_with = "lenient::obj")]
    pub background: Option<ColorCode>,
    #[serde(rename = "achtergrondRand", default, deserialize_with = "lenient::obj")]
    pub background_border: Option<ColorCode>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiLineRef {
    #[serde(rename = "entiteitnummer", default, deserialize_with = "lenient::s")]
    pub entity: String,
    #[serde(rename = "lijnnummer", default, deserialize_with = "lenient::s")]
    pub line: String,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiLineColors {
    #[serde(rename = "lijn", default)]
    pub line: ApiLineRef,
    #[serde(rename = "lijnkleurCodes", default, deserialize_with = "lenient::obj")]
    pub colors: Option<ApiLineColorCodes>,
}

/// "lijnLijnkleurCodesijst" (sic) is the name the API really sends.
#[derive(Deserialize, Default)]
struct LineColorList {
    #[serde(rename = "lijnLijnkleurCodesijst", default, deserialize_with = "lenient::list")]
    lines: Vec<ApiLineColors>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiColor {
    #[serde(default, deserialize_with = "lenient::s")]
    pub code: String,
    #[serde(default, deserialize_with = "lenient::opt")]
    pub hex: Option<String>,
}

#[derive(Deserialize, Default)]
struct ColorList {
    #[serde(rename = "kleuren", default, deserialize_with = "lenient::list")]
    colors: Vec<ApiColor>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiLineDirection {
    #[serde(rename = "entiteitnummer", default, deserialize_with = "lenient::s")]
    pub entity: String,
    #[serde(rename = "lijnnummer", default, deserialize_with = "lenient::s")]
    pub line: String,
    #[serde(rename = "richting", default, deserialize_with = "lenient::opt")]
    pub direction: Option<String>,
    #[serde(rename = "omschrijving", default, deserialize_with = "lenient::opt")]
    pub description: Option<String>,
}

#[derive(Deserialize, Default)]
struct LineDirectionList {
    #[serde(rename = "lijnrichtingen", default, deserialize_with = "lenient::list")]
    directions: Vec<ApiLineDirection>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiPeriod {
    #[serde(rename = "startDatum", default, deserialize_with = "lenient::opt")]
    pub start: Option<String>,
    #[serde(rename = "eindDatum", default, deserialize_with = "lenient::opt")]
    pub end: Option<String>,
}

/// A disruption (storing) or diversion (omleiding); both look the same. Translations are keyed by
/// Dutch language names: nederlands, frans, engels, duits.
#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiDisruption {
    #[serde(rename = "titel", default, deserialize_with = "lenient::opt")]
    pub title: Option<String>,
    #[serde(rename = "titelMeertalig", default, deserialize_with = "lenient::map")]
    pub titles: std::collections::HashMap<String, String>,
    #[serde(rename = "omschrijving", default, deserialize_with = "lenient::opt")]
    pub description: Option<String>,
    #[serde(rename = "omschrijvingMeertalig", default, deserialize_with = "lenient::map")]
    pub descriptions: std::collections::HashMap<String, String>,
    #[serde(rename = "periode", default, deserialize_with = "lenient::obj")]
    pub period: Option<ApiPeriod>,
    #[serde(rename = "lijnrichtingen", default, deserialize_with = "lenient::list")]
    pub line_directions: Vec<ApiLineDirection>,
}

#[derive(Deserialize, Default)]
struct DisruptionList {
    #[serde(rename = "storingen", default, deserialize_with = "lenient::list")]
    disruptions: Vec<ApiDisruption>,
    #[serde(rename = "omleidingen", default, deserialize_with = "lenient::list")]
    diversions: Vec<ApiDisruption>,
}

impl DisruptionList {
    fn all(self) -> Vec<ApiDisruption> {
        self.disruptions.into_iter().chain(self.diversions).collect()
    }
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiSearchLineDirection {
    #[serde(rename = "entiteitnummer", default, deserialize_with = "lenient::s")]
    pub entity: String,
    #[serde(rename = "lijnnummer", default, deserialize_with = "lenient::s")]
    pub line: String,
    #[serde(rename = "lijnNummerPubliek", default, deserialize_with = "lenient::opt")]
    pub public_number: Option<String>,
    #[serde(rename = "omschrijving", default, deserialize_with = "lenient::opt")]
    pub description: Option<String>,
    #[serde(rename = "kleurVoorGrond", default, deserialize_with = "lenient::opt")]
    pub foreground: Option<String>,
    #[serde(rename = "kleurAchterGrond", default, deserialize_with = "lenient::opt")]
    pub background: Option<String>,
    #[serde(rename = "kleurAchterGrondRand", default, deserialize_with = "lenient::opt")]
    pub background_border: Option<String>,
}

#[derive(Deserialize, Default)]
struct LineSearchResponse {
    #[serde(rename = "lijnrichtingen", default, deserialize_with = "lenient::list")]
    directions: Vec<ApiSearchLineDirection>,
}

/// One trip (rit) with its passages.
#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiTrip {
    #[serde(rename = "ritnummer", default, deserialize_with = "lenient::opt")]
    pub trip: Option<String>,
    #[serde(rename = "bestemming", default, deserialize_with = "lenient::opt")]
    pub destination: Option<String>,
    #[serde(rename = "plaatsBestemming", default, deserialize_with = "lenient::opt")]
    pub place_destination: Option<String>,
    #[serde(rename = "doorkomsten", default, deserialize_with = "lenient::list")]
    pub passages: Vec<ApiPassage>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiLineDirectionSchedule {
    #[serde(rename = "ritDoorkomsten", default, deserialize_with = "lenient::list")]
    pub trips: Vec<ApiTrip>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiMunicipalityRef {
    #[serde(rename = "omschrijving", default, deserialize_with = "lenient::opt")]
    pub name: Option<String>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ApiMunicipality {
    #[serde(rename = "gemeentenummer", default, deserialize_with = "lenient::s")]
    pub number: String,
    #[serde(rename = "omschrijving", default, deserialize_with = "lenient::opt")]
    pub name: Option<String>,
    #[serde(rename = "hoofdGemeente", default, deserialize_with = "lenient::obj")]
    pub main: Option<ApiMunicipalityRef>,
}

#[derive(Deserialize, Default)]
struct MunicipalityList {
    #[serde(rename = "gemeenten", default, deserialize_with = "lenient::list")]
    municipalities: Vec<ApiMunicipality>,
}

// ---------------------------------------------------------------- requests

fn base() -> String {
    test_base().map(str::to_string).unwrap_or_else(|| format!("https://{HOST}"))
}

fn error_message(code: u16, body: &[u8]) -> String {
    let detail = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("boodschap").or_else(|| v.get("message")).and_then(|m| m.as_str()).map(str::to_owned))
        .filter(|s| !s.trim().is_empty());
    match code {
        401 => t("De Lijn didn't accept your API key. Change it on the You page.").into(),
        403 => t("Your API key isn't allowed to do that. Check your subscription on data.delijn.be.").into(),
        404 => t("De Lijn doesn't know this stop or line any more").into(),
        429 => t("Too many requests to De Lijn right now. Wait a minute and try again.").into(),
        500..=599 => f("De Lijn's servers are having trouble (error {a0}). Try again in a moment.", &[("a0", &code)]),
        _ => detail.unwrap_or_else(|| f("De Lijn answered with error {a0}", &[("a0", &code)])),
    }
}

/// GET base+path with the key; the raw body.
/// At most this many De Lijn requests at once (a long list of saved or nearby stops asks for each).
static GATE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(6);

pub async fn get_raw(path: &str, query: &[(&str, String)], key: Option<String>) -> anyhow::Result<Vec<u8>> {
    let _turn = GATE.acquire().await;
    let k = match key.or_else(crate::data::apikey::current) {
        Some(k) if !k.is_empty() => k,
        _ => return fail(0, t("No API key set up")),
    };
    let mut url = reqwest::Url::parse(&(base() + path))?;
    {
        let mut q = url.query_pairs_mut();
        for (n, v) in query {
            q.append_pair(n, v);
        }
    }
    if url.query() == Some("") {
        url.set_query(None);
    }
    crate::api::check_host(&url, HOST)?;
    let r = crate::api::delijn_http()
        .get(url)
        .header("Ocp-Apim-Subscription-Key", k)
        .header("Accept", "application/json")
        .header("Cache-Control", "no-cache")
        .send()
        .await?;
    let status = r.status().as_u16();
    let body = read_limited(r, MAX_JSON_BYTES).await?;
    if !(200..300).contains(&status) {
        return fail(status, error_message(status, &body));
    }
    Ok(body)
}

async fn get<T: serde::de::DeserializeOwned>(path: &str, query: &[(&str, String)]) -> anyhow::Result<T> {
    let body = get_raw(path, query, None).await?;
    Ok(serde_json::from_slice(&body)?)
}

fn coordinate(v: f64) -> String {
    format!("{v:.5}")
}

fn stop_path(stop: &StopKey) -> String {
    format!("{CORE}/haltes/{}/{}", seg(&stop.entity), seg(&stop.number))
}

fn dir_path(line: &LineKey, direction: &str) -> String {
    format!("{CORE}/lijnen/{}/{}/lijnrichtingen/{}", seg(&line.entity), seg(&line.line), seg(direction))
}

/// Stops whose name matches `query`, from `start` on. Coordinates come back swapped and are put right here.
pub async fn search_stops(query: &str, max: usize, start: usize, key: Option<String>) -> anyhow::Result<StopSearchResponse> {
    let mut q = vec![("maxAantalHits", max.to_string())];
    if start > 0 {
        q.push(("startIndex", start.to_string()));
    }
    let body = get_raw(&format!("{SEARCH}/zoek/haltes/{}", seg(query.trim())), &q, key).await?;
    let mut r: StopSearchResponse = serde_json::from_slice(&body)?;
    for s in &mut r.stops {
        s.coordinate = s.coordinate.take().map(GeoCoordinate::fixed);
    }
    Ok(r)
}

/// Line directions matching `query`: a number on the bus ("71", "T1") or a place on the route.
pub async fn search_lines(query: &str, max: usize) -> anyhow::Result<Vec<ApiSearchLineDirection>> {
    Ok(get::<LineSearchResponse>(&format!("{SEARCH}/zoek/lijnrichtingen/{}", seg(query.trim())), &[("maxAantalHits", max.to_string())]).await?.directions)
}

/// Checks the key against the core API.
pub async fn entities(key: String) -> anyhow::Result<()> {
    get_raw(&format!("{CORE}/entiteiten"), &[], Some(key)).await.map(|_| ())
}

pub async fn stop(stop: &StopKey) -> anyhow::Result<ApiStop> {
    get(&stop_path(stop), &[]).await
}

/// Stops within `radius` metres of a point, nearest first (the API caps it at 50).
pub async fn stops_nearby(lat: f64, lon: f64, max: usize, radius: u32) -> anyhow::Result<NearbyResponse> {
    // Five decimals (about a metre) is all a stop search needs.
    get(&format!("{CORE}/haltes/indebuurt/{},{}", coordinate(lat), coordinate(lon)), &[("maxAantalHaltes", max.to_string()), ("radius", radius.to_string())]).await
}

/// The next departures at one stop, with live predictions where De Lijn has them.
pub async fn realtime(stop: &StopKey, max: usize) -> anyhow::Result<ApiStopSchedule> {
    get(&format!("{}/real-time", stop_path(stop)), &[("maxAantalDoorkomsten", max.to_string())]).await
}

fn stops_path(stops: &[StopKey]) -> String {
    stops.iter().map(|s| format!("{}_{}", seg(&s.entity), seg(&s.number))).collect::<Vec<_>>().join("_")
}

/// The next departures at several stops in one call.
pub async fn realtime_many(stops: &[StopKey], max: usize) -> anyhow::Result<Vec<ApiStopSchedule>> {
    if stops.is_empty() {
        return Ok(vec![]);
    }
    Ok(get::<StopScheduleList>(&format!("{CORE}/haltes/lijst/{}/real-time", stops_path(stops)), &[("maxAantalDoorkomsten", max.to_string())]).await?.schedules)
}

/// Several stops in one call.
pub async fn stops(stops: &[StopKey]) -> anyhow::Result<Vec<ApiStop>> {
    if stops.is_empty() {
        return Ok(vec![]);
    }
    Ok(get::<StopList>(&format!("{CORE}/haltes/lijst/{}", stops_path(stops)), &[]).await?.stops)
}

/// Line directions that call at a stop.
pub async fn stop_lines(stop: &StopKey) -> anyhow::Result<Vec<ApiLineDirection>> {
    Ok(get::<LineDirectionList>(&format!("{}/lijnrichtingen", stop_path(stop)), &[]).await?.directions)
}

pub async fn stop_disruptions(stop: &StopKey) -> anyhow::Result<Vec<ApiDisruption>> {
    Ok(get::<DisruptionList>(&format!("{}/storingen", stop_path(stop)), &[]).await?.all())
}

pub async fn stop_diversions(stop: &StopKey) -> anyhow::Result<Vec<ApiDisruption>> {
    Ok(get::<DisruptionList>(&format!("{}/omleidingen", stop_path(stop)), &[]).await?.all())
}

/// The full timetable at a stop for one day.
pub async fn timetable(stop: &StopKey, date: Date) -> anyhow::Result<ApiStopSchedule> {
    get(&format!("{}/dienstregelingen", stop_path(stop)), &[("datum", date.to_string())]).await
}

pub async fn municipalities() -> anyhow::Result<Vec<ApiMunicipality>> {
    Ok(get::<MunicipalityList>(&format!("{CORE}/gemeenten"), &[]).await?.municipalities)
}

pub async fn municipality_stops(number: &str) -> anyhow::Result<Vec<ApiStop>> {
    Ok(get::<StopList>(&format!("{CORE}/gemeenten/{}/haltes", seg(number)), &[]).await?.stops)
}

pub async fn line_directions(line: &LineKey) -> anyhow::Result<Vec<ApiLineDirection>> {
    Ok(get::<LineDirectionList>(&format!("{CORE}/lijnen/{}/{}/lijnrichtingen", seg(&line.entity), seg(&line.line)), &[]).await?.directions)
}

pub async fn line_stops(line: &LineKey, direction: &str) -> anyhow::Result<Vec<ApiStop>> {
    Ok(get::<StopList>(&format!("{}/haltes", dir_path(line, direction)), &[]).await?.stops)
}

pub async fn line_realtime(line: &LineKey, direction: &str) -> anyhow::Result<ApiLineDirectionSchedule> {
    get(&format!("{}/real-time", dir_path(line, direction)), &[]).await
}

/// One trip, stop by stop, on its service day.
pub async fn trip(line: &LineKey, direction: &str, trip: &str, date: Date) -> anyhow::Result<ApiLineDirectionSchedule> {
    get(&format!("{}/rit/{}", dir_path(line, direction), seg(trip)), &[("datum", date.to_string())]).await
}

/// Disruptions and diversions on one direction of a line today.
pub async fn line_disruptions(line: &LineKey, direction: &str) -> anyhow::Result<Vec<ApiDisruption>> {
    let (p1, p2) = (format!("{}/storingen", dir_path(line, direction)), format!("{}/omleidingen", dir_path(line, direction)));
    let (dis, div) = futures_util::join!(get::<DisruptionList>(&p1, &[]), get::<DisruptionList>(&p2, &[]));
    match (dis, div) {
        (Err(e), Err(_)) => Err(e),
        (a, b) => Ok(a.map(|d| d.all()).unwrap_or_default().into_iter().chain(b.map(|d| d.all()).unwrap_or_default()).collect()),
    }
}

fn lines_path(lines: &[LineKey]) -> String {
    lines.iter().map(|l| format!("{}_{}", seg(&l.entity), seg(&l.line))).collect::<Vec<_>>().join("_")
}

pub async fn lines(lines: &[LineKey]) -> anyhow::Result<Vec<ApiLine>> {
    if lines.is_empty() {
        return Ok(vec![]);
    }
    Ok(get::<LineList>(&format!("{CORE}/lijnen/lijst/{}", lines_path(lines)), &[]).await?.lines)
}

pub async fn line_colors(lines: &[LineKey]) -> anyhow::Result<Vec<ApiLineColors>> {
    if lines.is_empty() {
        return Ok(vec![]);
    }
    Ok(get::<LineColorList>(&format!("{CORE}/lijnen/lijst/{}/lijnkleuren", lines_path(lines)), &[]).await?.lines)
}

pub async fn colors() -> anyhow::Result<Vec<ApiColor>> {
    Ok(get::<ColorList>(&format!("{CORE}/kleuren"), &[]).await?.colors)
}
