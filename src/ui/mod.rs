// SPDX-License-Identifier: GPL-3.0-only
pub mod home;
pub mod journey;
pub mod line;
pub mod cover;
pub mod calm;
pub mod inview;
pub mod room;
mod title_slot;
pub mod in_front;
pub mod lock;
pub mod unreadable;
pub mod map;
#[cfg(feature = "maps")]
pub mod mapdrag;
pub mod fit;
pub mod month;
pub mod nearby;
pub mod plan;
pub mod route_map;
pub mod search;
pub mod settings;
pub mod setup;
pub mod stop;
pub mod stops;
pub mod transit;
pub mod trip;
pub mod hint;
pub mod number;
pub mod passing;
pub mod widgets;
pub mod window;
pub mod you;
pub mod keysfile;
pub mod leave;

use crate::api::delijn::{LineKey, StopKey};
use window::Window;

/// Opens what a launch request or LIJNCTRL_PAGE points at: a tab name, "go/HOME", "between/WORK", "leave-reminders", "stop/<entity>/<number>",
/// "timetable/<entity>/<number>", "line/<entity>/<line>[/<direction>]", "trip/<entity>/<line>/<direction>/<trip>/<date>[/<stop>]",
/// "town/<number>/<name>", "other/<stop id>", "place/<lat>/<lon>/<name>", "you", "settings", "apikey", "gtfs", "app-lock".
pub fn open_target(win: &Window, target: &str) {
    let parts: Vec<&str> = target.split('/').collect();
    let p = |i: usize| parts.get(i).copied().unwrap_or("");
    match p(0) {
        "stops" | "nearby" | "plan" | "search" => win.select_tab(p(0)),
        "go" => plan::go(win, if p(1) == "WORK" { crate::data::saved::Slot::Work } else { crate::data::saved::Slot::Home }),
        "between" => plan::commute(win, p(1) != "HOME"),
        "leave-reminders" => leave::open(win),
        "stop" if parts.len() >= 3 => stop::open(win, StopKey::new(p(1), p(2)), None),
        "timetable" if parts.len() >= 3 => stop::open_timetable(win, StopKey::new(p(1), p(2)), None),
        "line" if parts.len() >= 3 => line::open(win, LineKey::new(p(1), p(2)), parts.get(3).map(|s| s.to_string())),
        "trip" if parts.len() >= 6 => trip::open(win, LineKey::new(p(1), p(2)), p(3).into(), p(4).into(), p(5).into(), parts.get(6).map(|s| s.to_string())),
        "town" if parts.len() >= 3 => search::open_town(win, p(1).into(), p(2).into()),
        "other" if parts.len() >= 2 => stop::open_other(win, parts[1..].join("/"), String::new()),
        "place" if parts.len() >= 4 => {
            if let (Ok(a), Ok(b)) = (p(1).parse(), p(2).parse()) {
                search::open_place(win, a, b, p(3).into(), None);
            }
        }
        "journey" => journey::open(win, p(1).parse().unwrap_or(0)),
        "route-map" => journey::open_route_map(win, p(1).parse().unwrap_or(0)),
        "pick-from" => plan::pick_place(win, true, None, false),
        "pick-to" => plan::pick_place(win, false, None, false),
        "you" => you::open(win),
        "toast" => win.toast("A message that is long enough to wrap over two lines"),
        "settings" => settings::open(win),
        "apikey" => setup::open_change_key(win),
        "gtfs" => setup::open_gtfs_key(win),
        "app-lock" => lock::pin_request(win, lock::Request::Enable, || {}),
        _ => {}
    }
}
pub mod blurbar;
pub mod release;
#[cfg(feature = "testhooks")]
pub mod frametest;
#[cfg(feature = "testhooks")]
pub mod soak;
pub mod glow;
