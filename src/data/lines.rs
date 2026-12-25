// SPDX-License-Identifier: GPL-3.0-only
//! What a line looks like to passengers (LineInfo.kt): the number on the bus or tram, bus or tram,
//! and De Lijn's colours. Fetched in batches and kept on the phone (encrypted) for a week.
//! Departures only say which internal line they belong to; this turns "lijnnummer 7" into a yellow "T1".

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::api::delijn::{self, ApiSearchLineDirection, LineKey};
use crate::data::sealed;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LineInfo {
    pub entity: String,
    pub line: String,
    /// The number on the bus or tram, e.g. "T1" or "71".
    pub public_number: String,
    #[serde(default)]
    pub description: Option<String>,
    /// BUS, TRAM, METRO … as sent by De Lijn.
    #[serde(default)]
    pub transport_type: Option<String>,
    /// Hex colours without '#', e.g. "FFCC11".
    #[serde(default)]
    pub foreground: Option<String>,
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub background_border: Option<String>,
    #[serde(default)]
    pub fetched_at: i64,
}

impl LineInfo {
    pub fn key(&self) -> LineKey {
        LineKey::new(self.entity.clone(), self.line.clone())
    }
    pub fn is_tram(&self) -> bool {
        self.transport_type.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("TRAM"))
    }
    /// A badge for another operator or a planned ride: just a number and colours.
    pub fn plain(number: &str, foreground: Option<String>, background: Option<String>) -> Self {
        Self { entity: String::new(), line: String::new(), public_number: number.into(), description: None, transport_type: None, foreground, background, background_border: None, fetched_at: 0 }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct CacheFile {
    lines: Vec<LineInfo>,
    colors: HashMap<String, String>,
    #[serde(rename = "colorsAt")]
    colors_at: i64,
}

struct Cache {
    lines: HashMap<String, LineInfo>,
    colors: HashMap<String, String>,
    colors_at: i64,
    loaded: bool,
    failed_at: HashMap<String, i64>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
static ENSURE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const MAX_AGE_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const RETRY_AFTER_MS: i64 = 5 * 60 * 1000;
const BATCH: usize = 10;

fn path() -> std::path::PathBuf {
    gtk::glib::user_cache_dir().join("lijnctrl").join("lines.json")
}

fn with<T>(f: impl FnOnce(&mut Cache) -> T) -> T {
    let mut g = CACHE.lock().unwrap();
    let c = g.get_or_insert_with(|| Cache { lines: HashMap::new(), colors: HashMap::new(), colors_at: 0, loaded: false, failed_at: HashMap::new() });
    if !c.loaded {
        c.loaded = true;
        match sealed::read(&path()) {
            Ok(Some(b)) => {
                if let Ok(f) = serde_json::from_slice::<CacheFile>(&b) {
                    c.lines = f.lines.into_iter().map(|l| (l.key().to_string(), l)).collect();
                    c.colors = f.colors;
                    c.colors_at = f.colors_at;
                } else {
                    let _ = std::fs::remove_file(path());
                }
            }
            Ok(None) => {}
            // The keyring doesn't answer now: looked at again the next time.
            Err(sealed::Fault::Silent) => c.loaded = false,
            // Only a cache: one that can't be opened is deleted and fetched again.
            Err(sealed::Fault::Broken) => {
                let _ = std::fs::remove_file(path());
            }
        }
    }
    f(c)
}

fn save() {
    if with(|c| !c.loaded) {
        return;
    }
    let file = with(|c| CacheFile { lines: c.lines.values().cloned().collect(), colors: c.colors.clone(), colors_at: c.colors_at });
    if let Ok(j) = serde_json::to_vec(&file) {
        sealed::write_sealed_only(&path(), &j);
    }
}

/// The known info of a line (no network).
pub fn get(key: &LineKey) -> Option<LineInfo> {
    with(|c| c.lines.get(&key.to_string()).cloned())
}

/// Makes sure `keys` are known (and not older than a week). Failures leave the badge plain.
pub async fn ensure(keys: Vec<LineKey>) {
    let _g = ENSURE.lock().await;
    let now = crate::time::now_ms();
    let mut missing: Vec<LineKey> = with(|c| {
        keys.into_iter()
            .filter(|k| {
                let s = k.to_string();
                let stale = c.lines.get(&s).is_none_or(|l| now - l.fetched_at > MAX_AGE_MS);
                let recent_fail = c.failed_at.get(&s).is_some_and(|t| now - t < RETRY_AFTER_MS);
                stale && !recent_fail
            })
            .collect()
    });
    missing.sort();
    missing.dedup();
    if missing.is_empty() {
        return;
    }
    let need_colors = with(|c| c.colors.is_empty() || now - c.colors_at > MAX_AGE_MS);
    if need_colors {
        if let Ok(list) = delijn::colors().await {
            let m: HashMap<String, String> = list.into_iter().filter_map(|c| c.hex.map(|h| (c.code, h.trim_start_matches('#').to_string()))).collect();
            with(|c| {
                c.colors = m;
                c.colors_at = now;
            });
        }
    }
    let colors = with(|c| c.colors.clone());
    let mut fetched = vec![];
    for batch in missing.chunks(BATCH) {
        match delijn::lines(batch).await {
            Ok(info) => {
                let codes = delijn::line_colors(batch).await.unwrap_or_default();
                for k in batch {
                    let Some(l) = info.iter().find(|l| l.entity == k.entity && l.line == k.line) else { continue };
                    let cc = codes.iter().find(|c| c.line.entity == k.entity && c.line.line == k.line).and_then(|c| c.colors.clone());
                    let col = |x: Option<&delijn::ColorCode>| x.and_then(|c| c.code.as_ref()).and_then(|c| colors.get(c)).cloned();
                    fetched.push(LineInfo {
                        entity: k.entity.clone(),
                        line: k.line.clone(),
                        public_number: l.public_number.clone().filter(|p| !p.trim().is_empty()).unwrap_or_else(|| k.line.clone()),
                        description: l.description.clone(),
                        transport_type: l.transport_type.clone(),
                        foreground: col(cc.as_ref().and_then(|c| c.foreground.as_ref())),
                        background: col(cc.as_ref().and_then(|c| c.background.as_ref())),
                        background_border: col(cc.as_ref().and_then(|c| c.background_border.as_ref())),
                        fetched_at: now,
                    });
                }
            }
            Err(_) => with(|c| {
                for k in batch {
                    c.failed_at.insert(k.to_string(), now);
                }
            }),
        }
    }
    if !fetched.is_empty() {
        with(|c| {
            for l in fetched {
                c.lines.insert(l.key().to_string(), l);
            }
        });
        let _ = tokio::task::spawn_blocking(save).await;
    }
}

/// Lines found by the search API already come with their number and colours: kept straight away
/// (the transport type is filled in later, when the line is looked up fully).
pub fn remember(found: &[ApiSearchLineDirection]) {
    with(|c| {
        for d in found {
            let k = LineKey::new(d.entity.clone(), d.line.clone()).to_string();
            if c.lines.contains_key(&k) {
                continue;
            }
            c.lines.insert(
                k,
                LineInfo {
                    entity: d.entity.clone(),
                    line: d.line.clone(),
                    public_number: d.public_number.clone().filter(|p| !p.trim().is_empty()).unwrap_or_else(|| d.line.clone()),
                    description: d.description.clone(),
                    transport_type: None,
                    foreground: d.foreground.as_ref().map(|c| c.trim_start_matches('#').to_string()),
                    background: d.background.as_ref().map(|c| c.trim_start_matches('#').to_string()),
                    background_border: d.background_border.as_ref().map(|c| c.trim_start_matches('#').to_string()),
                    fetched_at: 0,
                },
            );
        }
    });
}
