// SPDX-License-Identifier: GPL-3.0-only
//! A line (LineScreen.kt): its route in both directions, stop by stop, where its buses or trams are
//! heading next, its disruptions, and a map with every vehicle on the line live.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;

use crate::api::delijn::{self, ApiDisruption, ApiLineDirection, ApiLineDirectionSchedule, ApiStop, LineKey, StopKey};
use crate::api::departures;
use crate::api::gtfs::LiveTarget;
use crate::api::transitous::{Journey, JourneyLeg, LatLon, LegMode};
use crate::data::{lines, prefs, saved};
use crate::i18n::{f, p, t};
use crate::ui::route_map::{MapStop, Options, RouteMap};
use crate::ui::window::Window;
use crate::ui::{transit, widgets};
use crate::{rt, time};

/// "Flanders Expo - Kouter - Moscou" → "Moscou": where a direction ends.
pub fn direction_end(description: Option<&str>) -> Option<String> {
    let d = description?;
    let last = d.split(" - ").last()?.split("- ").last()?.split(" -").last()?.trim();
    if last.is_empty() { None } else { Some(last.to_string()) }
}

#[derive(Default)]
struct State {
    directions: Option<Vec<ApiLineDirection>>,
    selected: Option<String>,
    stops: Option<Vec<ApiStop>>,
    live: Option<ApiLineDirectionSchedule>,
    disruptions: Vec<ApiDisruption>,
    error: Option<String>,
    show_map: bool,
}

pub fn open(win: &Window, key: LineKey, initial_direction: Option<String>) {
    let state = Rc::new(RefCell::new(State { selected: initial_direction, ..Default::default() }));
    let stack = gtk::Stack::new();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_bottom(32);
    stack.add_named(&widgets::scroll(&body), Some("list"));
    let map_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    stack.add_named(&map_box, Some("map"));
    let (page, header) = widgets::page(&f("Line {a0}", &[("a0", &key.line)]), &stack);
    let star = gtk::Button::builder().css_classes(["flat"]).build();
    let map_btn = widgets::icon_button("lijn-map-symbolic", t("Show map"), |_| {});
    map_btn.set_visible(false);
    header.pack_end(&star);
    header.pack_end(&map_btn);
    let vehicles: Rc<RefCell<Vec<LiveTarget>>> = Rc::new(RefCell::new(vec![]));
    let map_key: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));

    let load_direction: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let render: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let call = |c: &Rc<RefCell<Option<Rc<dyn Fn()>>>>| {
        let f_now = c.borrow().clone();
        if let Some(f) = f_now {
            f();
        }
    };

    let direction_chips = {
        let (state, load_direction) = (state.clone(), load_direction.clone());
        move || -> Option<gtk::ScrolledWindow> {
            let st = state.borrow();
            let dirs = st.directions.clone().unwrap_or_default();
            if dirs.len() < 2 {
                return None;
            }
            let items: Vec<(String, String)> = dirs.iter().map(|d| (d.direction.clone().unwrap_or_default(), f("to {a0}", &[("a0", &direction_end(d.description.as_deref()).unwrap_or_else(|| d.direction.clone().unwrap_or_default()))]))).collect();
            let (state2, ld) = (state.clone(), load_direction.clone());
            Some(widgets::chips(items, st.selected.clone(), move |d| {
                if state2.borrow().selected.as_deref() != Some(d.as_str()) {
                    state2.borrow_mut().selected = Some(d);
                    let f_now = ld.borrow().clone();
                    if let Some(f) = f_now {
                        f();
                    }
                }
            }))
        }
    };
    let direction_chips = Rc::new(direction_chips);

    let build_map = {
        let (win, state, map_box, key, vehicles, map_key, direction_chips) = (win.clone(), state.clone(), map_box.clone(), key.clone(), vehicles.clone(), map_key.clone(), direction_chips.clone());
        move || {
            let st = state.borrow();
            let want = st.selected.clone().unwrap_or_default();
            if map_key.borrow().as_deref() == Some(want.as_str()) {
                return;
            }
            let Some(stops) = st.stops.clone() else { return };
            let with_pos: Vec<(ApiStop, LatLon)> = stops.into_iter().filter_map(|s| s.point().map(|(a, b)| (s.clone(), LatLon { lat: a, lon: b }))).collect();
            if with_pos.len() < 2 {
                return;
            }
            drop(st);
            map_key.replace(Some(want));
            widgets::clear(&map_box);
            if let Some(c) = direction_chips() {
                map_box.append(&c);
            }
            let info = lines::get(&key);
            let mut leg = JourneyLeg::blank(if info.as_ref().is_some_and(|i| i.is_tram()) { LegMode::Tram } else { LegMode::Bus }, with_pos[0].0.name.as_deref().unwrap_or(""), with_pos.last().unwrap().0.name.as_deref().unwrap_or(""), 0, 0);
            leg.badge = Some(info.as_ref().map(|i| i.public_number.clone()).unwrap_or(key.line.clone()));
            leg.line = Some(key.clone());
            leg.path = with_pos.iter().map(|x| x.1).collect();
            let extra: Vec<MapStop> = with_pos.iter().map(|(s, p)| MapStop { point: *p, name: s.name.clone().unwrap_or(s.number.clone()), stop: Some(StopKey::new(s.entity.clone(), s.number.clone())) }).collect();
            let j = Journey { legs: vec![leg], source: "line".into() };
            let rm = RouteMap::new(&win, &j, Options { interactive: true, extra_stops: extra, live_targets: Some(vec![]), focus_on_bus: false, extra_vehicles: vehicles.clone(), live: true });
            rm.widget.set_vexpand(true);
            map_box.append(&rm.widget);
        }
    };
    let build_map = Rc::new(build_map);

    let r: Rc<dyn Fn()> = {
        let (win, state, body, page, key, star, map_btn, stack, direction_chips, build_map) = (win.clone(), state.clone(), body.clone(), page.clone(), key.clone(), star.clone(), map_btn.clone(), stack.clone(), direction_chips.clone(), build_map.clone());
        let load_direction = load_direction.clone();
        Rc::new(move || {
            let info = lines::get(&key);
            let number = info.as_ref().map(|i| i.public_number.clone()).unwrap_or(key.line.clone());
            page.set_title(&f("Line {a0}", &[("a0", &number)]));
            let is_saved = saved::get().lines.iter().any(|l| l.key() == key);
            star.set_icon_name(if is_saved { "starred-symbolic" } else { "non-starred-symbolic" });
            star.set_tooltip_text(Some(if is_saved { t("Remove line from Stops") } else { t("Add line to Stops") }));
            if is_saved {
                star.add_css_class("accent-text");
            } else {
                star.remove_css_class("accent-text");
            }
            let st = state.borrow();
            let has_map = st.stops.as_ref().is_some_and(|s| s.iter().filter(|x| x.point().is_some()).count() >= 2);
            map_btn.set_visible(has_map);
            map_btn.set_icon_name(if st.show_map { "view-list-symbolic" } else { "lijn-map-symbolic" });
            map_btn.set_tooltip_text(Some(if st.show_map { t("Show list") } else { t("Show map") }));
            let show_map = st.show_map && has_map;
            stack.set_visible_child_name(if show_map { "map" } else { "list" });
            drop(st);
            if show_map {
                build_map();
            }
            widgets::clear(&body);
            let st = state.borrow();
            if let Some(e) = &st.error {
                if st.directions.is_none() || st.stops.is_none() {
                    let ld = load_direction.clone();
                    body.append(&widgets::empty_with_button("dialog-warning-symbolic", t("Couldn't load this"), Some(e), t("Retry"), move || {
                        let f_now = ld.borrow().clone();
                        if let Some(f) = f_now {
                            f();
                        }
                    }));
                    return;
                }
            }
            if st.directions.is_none() {
                body.append(&widgets::loading());
                return;
            }
            let now = time::now();
            let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            head.set_margin_start(20);
            head.set_margin_end(20);
            head.set_margin_top(8);
            head.set_margin_bottom(8);
            head.append(&transit::line_badge(info.as_ref(), &key.line, true, 56));
            let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
            col.append(&widgets::text(info.as_ref().and_then(|i| i.description.as_deref()).unwrap_or(""), &[]));
            let on_road = st.live.as_ref().map(|l| l.trips.iter().filter(|tr| tr.passages.iter().any(|p| time::parse_local(p.realtime.as_deref()).or_else(|| time::parse_local(p.scheduled.as_deref())).is_some_and(|x| x > now))).count());
            let sub = [Some(transit::kind_name(info.as_ref()).to_string()), on_road.map(|n| p("{n} on the road now", "{n} on the road now", n as i64, &[]))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            col.append(&widgets::text(&sub, &["dim-label", "caption"]));
            head.append(&col);
            body.append(&head);
            if let Some(c) = direction_chips() {
                body.append(&c);
            }
            let language = prefs::load().message_language_key();
            for d in &st.disruptions {
                let c = widgets::card(&transit::disruption_card(&departures::localized(d, language)), false);
                c.set_margin_start(20);
                c.set_margin_end(20);
                c.set_margin_top(6);
                c.set_margin_bottom(6);
                body.append(&c);
            }
            let Some(stops) = &st.stops else {
                body.append(&widgets::loading());
                return;
            };
            // Where each vehicle on the road is heading next: its first stop still to come, and when.
            let mut approaching: HashMap<String, i64> = HashMap::new();
            for tr in st.live.as_ref().map(|l| l.trips.clone()).unwrap_or_default() {
                let next = tr.passages.iter().find_map(|p| {
                    let at = time::parse_local(p.realtime.as_deref()).or_else(|| time::parse_local(p.scheduled.as_deref()))?;
                    if at > now { Some((p.stop_number.clone()?, at)) } else { None }
                });
                if let Some((stop, at)) = next {
                    let e = approaching.entry(stop).or_insert(at);
                    if at < *e {
                        *e = at;
                    }
                }
            }
            let tram = info.as_ref().is_some_and(|i| i.is_tram());
            let n = stops.len();
            for (i, s) in stops.iter().enumerate() {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                row.set_margin_start(20);
                row.set_margin_end(20);
                row.set_size_request(-1, 52);
                row.append(&crate::ui::trip::route_line(i == 0, i + 1 == n, false, false));
                let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
                col.set_hexpand(true);
                col.set_valign(gtk::Align::Center);
                col.set_margin_top(8);
                col.set_margin_bottom(8);
                col.append(&gtk::Label::builder().label(s.name.clone().unwrap_or(s.number.clone())).xalign(0.0).wrap(true).lines(4).ellipsize(gtk::pango::EllipsizeMode::End).build());
                if let Some(m) = &s.municipality {
                    col.append(&gtk::Label::builder().label(m).xalign(0.0).css_classes(["dim-label", "caption"]).build());
                }
                row.append(&col);
                if let Some(at) = approaching.get(&s.number) {
                    let minutes = (at - now).div_euclid(60);
                    let b = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                    b.add_css_class("arriving-badge");
                    b.set_valign(gtk::Align::Center);
                    b.set_halign(gtk::Align::Start);
                    b.append(&gtk::Image::from_icon_name(if tram { "lijn-tram-symbolic" } else { "lijn-bus-symbolic" }));
                    b.append(&gtk::Label::new(Some(&if minutes <= 0 { t("Now").to_string() } else { f("{a0} min", &[("a0", &minutes)]) })));
                    // (Beside a long word, "Now" made the page wider than the screen in French.)
                    if crate::ui::transit::large_text() { col.append(&b) } else { row.append(&b) }
                }
                let (w, k, name) = (win.clone(), s.key(), s.name.clone());
                body.append(&widgets::row_button(&row, move || crate::ui::stop::open(&w, k.clone(), name.clone())));
            }
            let note = widgets::text(t("The badge next to a stop shows the next bus or tram heading there and when it's due, live where De Lijn tracks it."), &["dim-label", "caption"]);
            note.set_margin_start(22);
            note.set_margin_end(22);
            note.set_margin_top(12);
            body.append(&note);
        })
    };
    let r = widgets::gently(r);
    render.replace(Some(r.clone()));

    // The stops and disruptions of the chosen direction.
    let ld: Rc<dyn Fn()> = {
        let (state, render, key) = (state.clone(), render.clone(), key.clone());
        Rc::new(move || {
            let (state, render, key) = (state.clone(), render.clone(), key.clone());
            {
                let mut s = state.borrow_mut();
                s.error = None;
                s.stops = None;
                s.live = None;
                s.disruptions = vec![];
            }
            call(&render);
            rt::spawn_local(async move {
                if state.borrow().directions.is_none() {
                    let k = key.clone();
                    match rt::run(async move {
                        let d = delijn::line_directions(&k).await;
                        lines::ensure(vec![k]).await;
                        d
                    })
                    .await
                    {
                        Ok(list) => {
                            let mut s = state.borrow_mut();
                            if s.selected.as_ref().is_none_or(|sel| !list.iter().any(|d| d.direction.as_ref() == Some(sel))) {
                                s.selected = list.first().and_then(|d| d.direction.clone());
                            }
                            s.directions = Some(list);
                        }
                        Err(e) => {
                            state.borrow_mut().error = Some(crate::api::humanize(&e));
                            call(&render);
                            return;
                        }
                    }
                }
                let Some(dir) = state.borrow().selected.clone() else {
                    state.borrow_mut().stops = Some(vec![]);
                    call(&render);
                    return;
                };
                let (k, d2) = (key.clone(), dir.clone());
                let (stops, dis, live) = rt::run(async move {
                    let (a, b, c) = futures_util::join!(delijn::line_stops(&k, &d2), delijn::line_disruptions(&k, &d2), delijn::line_realtime(&k, &d2));
                    (a, b.unwrap_or_default(), c.ok())
                })
                .await;
                if state.borrow().selected.as_deref() != Some(dir.as_str()) {
                    return;
                }
                {
                    let mut s = state.borrow_mut();
                    match stops {
                        Ok(l) => s.stops = Some(l),
                        Err(e) => s.error = Some(crate::api::humanize(&e)),
                    }
                    s.disruptions = departures::dedup(dis);
                    s.live = live;
                }
                call(&render);
            });
        })
    };
    load_direction.replace(Some(ld.clone()));
    // The loaders refer to themselves through these cells: let go of them with the screen.
    {
        let (a, b) = (load_direction.clone(), render.clone());
        crate::ui::release::on_close(&page, move || {
            a.take();
            b.take();
        });
    }
    ld();
    // Live vehicles every 30 seconds; the map's targets every two minutes.
    {
        let (state, render, key, vehicles) = (state.clone(), render.clone(), key.clone(), vehicles.clone());
        let last_targets = Rc::new(std::cell::Cell::new(0i64));
        widgets::every(&body, crate::ui::stops::REFRESH_S, move || {
            let Some(dir) = state.borrow().selected.clone() else { return };
            let (state, render, key, vehicles, last_targets) = (state.clone(), render.clone(), key.clone(), vehicles.clone(), last_targets.clone());
            rt::spawn_local(async move {
                let d2 = dir.clone();
                if let Ok(r) = rt::run(async move { delijn::line_realtime(&key, &d2).await }).await {
                    if state.borrow().selected.as_deref() == Some(dir.as_str()) {
                        let now = time::now();
                        if now - last_targets.get() >= 120 || vehicles.borrow().is_empty() {
                            last_targets.set(now);
                            vehicles.replace(targets_of(&r, now));
                        }
                        state.borrow_mut().live = Some(r);
                        if !state.borrow().show_map {
                            call(&render);
                        }
                    }
                }
            });
        });
    }
    {
        let render = render.clone();
        transit::tick_now(&body, move || {
            let f_now = render.borrow().clone();
            if let Some(f) = f_now {
                f();
            }
        });
    }
    {
        let (state, render, vehicles) = (state.clone(), render.clone(), vehicles.clone());
        map_btn.connect_clicked(move |_| {
            let show = !state.borrow().show_map;
            state.borrow_mut().show_map = show;
            if show {
                if let Some(l) = state.borrow().live.as_ref() {
                    vehicles.replace(targets_of(l, time::now()));
                }
            }
            let f_now = render.borrow().clone();
            if let Some(f) = f_now {
                f();
            }
        });
    }
    {
        let key = key.clone();
        star.connect_clicked(move |_| {
            let info = lines::get(&key);
            saved::toggle_line(saved::SavedLine { entity: key.entity.clone(), line: key.line.clone(), public_number: info.as_ref().map(|i| i.public_number.clone()).unwrap_or(key.line.clone()), description: info.and_then(|i| i.description) });
        });
    }
    {
        let render = render.clone();
        saved::watch(&body, move || {
            let f_now = render.borrow().clone();
            if let Some(f) = f_now {
                f();
            }
        });
    }
    win.push(&page);
    if crate::hook!("LIJNCTRL_SHOW_MAP").is_ok() {
        gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(4), move || map_btn.emit_clicked());
    }
}

/// Every trip on the road in this direction, as something to find in the live feed.
fn targets_of(live: &ApiLineDirectionSchedule, now: i64) -> Vec<LiveTarget> {
    live.trips
        .iter()
        .filter_map(|tr| {
            let stops: HashMap<String, i64> = tr
                .passages
                .iter()
                .filter_map(|p| {
                    let n = p.stop_number.clone()?;
                    let at = time::parse_local(p.realtime.as_deref()).or_else(|| time::parse_local(p.scheduled.as_deref()))?;
                    if at < now - 300 { None } else { Some((n, at)) }
                })
                .collect();
            if stops.is_empty() { None } else { Some(LiveTarget { stops, trip_number: tr.trip.clone() }) }
        })
        .collect()
}
