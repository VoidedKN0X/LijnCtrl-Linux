// SPDX-License-Identifier: GPL-3.0-only
//! The Nearby tab (NearbyScreen.kt, StopMap.kt): De Lijn stops on an OpenStreetMap map, and the stops
//! near you in a sheet you pull up from the bottom, as a list or as one departures board. Your location
//! is read once, only when you ask (or when Nearby opens once location was allowed), and is only sent
//! to De Lijn to look up the stops around it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::api::delijn::{self, ApiNearbyStop, StopKey};
use crate::api::departures::{self, Departure, Disruption};
use crate::data::{lines, prefs};
use crate::i18n::{f, t};
use crate::location::{self, Fix};
use crate::ui::map::{self, MapView, Marker};
use crate::ui::window::Window;
use crate::ui::{transit, widgets};
use crate::{repo, rt, time};

/// Below this zoom level the map shows too much ground to list stops.
const MIN_STOP_ZOOM: f64 = 15.0;
/// How many of the closest stops the departures board looks at.
const BOARD_STOPS: usize = 8;
const PEEK: i32 = 200;

#[derive(Clone)]
enum NearbyState {
    Idle,
    Locating,
    NoFix,
    LocationOff,
    Failed(String),
    Found(Vec<ApiNearbyStop>),
}

thread_local! {
    /// The last place the map looked at, so it opens there again.
    static MEMORY: Cell<Option<(f64, f64, f64)>> = const { Cell::new(None) };
}

pub fn tab(win: &Window) -> gtk::Widget {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let refresh = widgets::square_button("view-refresh-symbolic", t("Refresh"), |_| {});
    root.append(&crate::ui::home::tab_header(win, t("Nearby"), Some(refresh.upcast_ref())));

    let area = gtk::Overlay::new();
    area.set_vexpand(true);
    // With little height the map's buttons would lie over those of the header.
    area.set_overflow(gtk::Overflow::Hidden);
    let map_view = stop_map(win);
    area.set_child(Some(&map_view.0));
    // The sheet with the stops near you, pulled up from the bottom.
    let sheet = gtk::Box::new(gtk::Orientation::Vertical, 0);
    sheet.add_css_class("sheet");
    let handle_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    handle_box.append(&gtk::Box::builder().css_classes(["sheet-handle"]).halign(gtk::Align::Center).build());
    let sheet_label = widgets::label(t("Stops near you"));
    sheet_label.set_margin_start(20);
    sheet_label.set_margin_top(6);
    sheet_label.set_margin_bottom(6);
    handle_box.append(&sheet_label);
    sheet.append(&handle_box);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.set_vexpand(true);
    content.set_margin_bottom(widgets::BOTTOM_CLEARANCE);
    sheet.append(&content);
    // How far the sheet was pulled up: 0 is its first height, i32::MAX as far as it goes.
    let height = Rc::new(Cell::new(0));
    area.add_overlay(&sheet);
    {
        let (sheet2, height2) = (sheet.clone(), height.clone());
        area.connect_get_child_position(move |a, child| {
            (child == sheet2.upcast_ref::<gtk::Widget>()).then(|| {
                let h = height2.get().clamp(first_height(&sheet2, a), full_height(&sheet2, a));
                // Never smaller than the sheet's own least size (a very low window): what doesn't fit is below the edge.
                let least = sheet2.measure(gtk::Orientation::Horizontal, -1).0;
                let width = a.width().max(least);
                gtk::gdk::Rectangle::new(0, a.height() - h, width, h.max(sheet2.measure(gtk::Orientation::Vertical, width).0))
            })
        });
        // "My location" and the map's credit stand above the sheet, and only where they fit as a whole.
        let sheet2 = sheet.clone();
        map_view.0.connect_get_child_position(move |a, child| {
            let button = child.has_css_class("map-fab");
            if !button && !child.has_css_class("map-credit") {
                return None;
            }
            let (_, w, _, _) = child.measure(gtk::Orientation::Horizontal, -1);
            let (_, h, _, _) = child.measure(gtk::Orientation::Vertical, w);
            let y = a.height() - first_height(&sheet2, a) - h;
            child.set_child_visible(y >= 0);
            Some(gtk::gdk::Rectangle::new(if button { a.width() - w } else { 0 }, y.max(0), w, h))
        });
    }
    // Drag the handle (or tap it) to pull the sheet up or down. The finger is followed over the map: the handle moves along
    // with it, so a distance measured on the handle is never the finger's.
    {
        let drag = gtk::GestureDrag::new();
        let finger = {
            let (handle, area) = (handle_box.clone(), area.clone());
            move |g: &gtk::GestureDrag| {
                let (_, y) = g.start_point()?;
                let (_, dy) = g.offset().unwrap_or_default();
                handle.compute_point(&area, &gtk::graphene::Point::new(0.0, (y + dy) as f32)).map(|p| p.y() as i32)
            }
        };
        // Where the finger went down, and how high the sheet was then.
        let start = Rc::new(Cell::new((0, 0)));
        let (sheet2, start2, area2, finger2) = (sheet.clone(), start.clone(), area.clone(), finger.clone());
        drag.connect_drag_begin(move |g, _, _| {
            if let Some(y) = finger2(g) {
                start2.set((y, sheet2.height().clamp(first_height(&sheet2, &area2), full_height(&sheet2, &area2))));
            }
        });
        let (height3, start3, area3, finger3) = (height.clone(), start.clone(), area.clone(), finger.clone());
        drag.connect_drag_update(move |g, _, _| {
            if let Some(y) = finger3(g) {
                let (y0, h) = start3.get();
                height3.set((h + y0 - y).max(1));
                area3.queue_allocate();
            }
        });
        let (sheet4, height4, area4) = (sheet.clone(), height.clone(), area.clone());
        drag.connect_drag_end(move |g, _, _| {
            let Some(y) = finger(g) else { return };
            let (y0, h) = start.get();
            let (min, max) = (first_height(&sheet4, &area4), full_height(&sheet4, &area4));
            let up = if (y - y0).abs() < 6 { h <= min + 20 } else { h + y0 - y > (min + max) / 2 };
            height4.set(if up { i32::MAX } else { 0 });
            area4.queue_allocate();
        });
        handle_box.add_controller(drag);
    }

    let state = Rc::new(RefCell::new(NearbyState::Idle));
    // For tests on a device: LIJNCTRL_NEARBY_BOARD=1 opens the sheet on the departures board.
    let board = Rc::new(Cell::new(crate::hook!("LIJNCTRL_NEARBY_BOARD").is_ok()));
    let board_guard: Rc<RefCell<Option<gtk::Box>>> = Rc::new(RefCell::new(None));
    let locate: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let call = |c: &Rc<RefCell<Option<Rc<dyn Fn()>>>>| {
        let f_now = c.borrow().clone();
        if let Some(f) = f_now {
            f();
        }
    };
    let render: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let r: Rc<dyn Fn()> = {
        let (win, content, state, board, locate, render, board_guard) = (win.clone(), content.clone(), state.clone(), board.clone(), locate.clone(), render.clone(), board_guard.clone());
        Rc::new(move || {
            widgets::clear(&content);
            board_guard.replace(None);
            let radius = prefs::load().nearby_radius;
            let retry = {
                let locate = locate.clone();
                move || call(&locate)
            };
            match state.borrow().clone() {
                NearbyState::Idle => {
                    // The sheet's heading already says "Stops near you": the button comes first, so it
                    // shows in the sheet's first height (a big icon and title filled it, and the
                    // button was cut off below).
                    let v = gtk::Box::new(gtk::Orientation::Vertical, 12);
                    v.set_margin_start(20);
                    v.set_margin_end(20);
                    v.set_margin_top(6);
                    let b = gtk::Button::builder().halign(gtk::Align::Center).css_classes(["pill", "suggested-action"]).build();
                    b.set_child(Some(&gtk::Label::builder().label(t("Find stops near me")).wrap(true).justify(gtk::Justification::Center).build()));
                    b.connect_clicked(move |_| retry());
                    v.append(&b);
                    v.append(&widgets::text(t("LijnCtrl reads your location once, only when you ask, using your phone's own location service. It's only sent to De Lijn to find the stops around you, and never kept."), &["dim-label", "caption"]));
                    content.append(&widgets::scroll_plain(&v));
                }
                NearbyState::Locating => {
                    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
                    let l = widgets::text(t("Finding where you are…"), &["dim-label"]);
                    l.set_margin_start(20);
                    b.append(&l);
                    b.append(&widgets::loading());
                    content.append(&b);
                }
                NearbyState::LocationOff => {
                    let w = win.clone();
                    let v = widgets::empty_with_button("location-services-disabled-symbolic", t("Location is off"), Some(t("Turn on location in your phone's settings to find stops near you.")), t("Open location settings"), move || open_location_settings(&w));
                    content.append(&widgets::scroll_plain(&v));
                }
                NearbyState::NoFix => {
                    let v = widgets::empty_with_button("location-services-disabled-symbolic", t("Couldn't find where you are"), Some(t("Your phone didn't get a location in time. Try again outside or near a window.")), t("Try again"), retry);
                    content.append(&widgets::scroll_plain(&v));
                }
                NearbyState::Failed(m) => {
                    let v = widgets::empty_with_button("location-services-disabled-symbolic", t("Couldn't load this"), Some(&m), t("Try again"), retry);
                    content.append(&widgets::scroll_plain(&v));
                }
                NearbyState::Found(stops) if stops.is_empty() => {
                    content.append(&widgets::scroll_plain(&widgets::empty("location-services-disabled-symbolic", t("No stops nearby"), Some(&f("There are no De Lijn stops within {a0} metres of you. A larger distance can be set in Settings.", &[("a0", &radius)])))));
                }
                NearbyState::Found(stops) => {
                    // Two views of the same stops: the stops themselves, or every departure from them.
                    let (b2, rr) = (board.clone(), render.clone());
                    let chips = widgets::chips(vec![(false, t("Stops").to_string()), (true, t("Departures").to_string())], Some(board.get()), move |v| {
                        if b2.get() != v {
                            b2.set(v);
                            let rr = rr.clone();
                            glib::idle_add_local_once(move || {
                                let f_now = rr.borrow().clone();
                                if let Some(f) = f_now {
                                    f();
                                }
                            });
                        }
                    });
                    content.append(&chips);
                    if board.get() {
                        let b = departures_board(&win, &stops);
                        content.append(&b);
                        board_guard.replace(Some(b));
                        return;
                    }
                    let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
                    for s in &stops {
                        list.append(&crate::ui::search::stop_result_row(&win, &s.entity(), &s.id, s.name.as_deref().unwrap_or(&s.id), None, s.metres().map(|m| f("{a0} m", &[("a0", &m)]))));
                    }
                    let foot = widgets::text(&f("Stops within {a0} metres, closest first.", &[("a0", &radius)]), &["dim-label", "caption"]);
                    foot.set_margin_start(20);
                    foot.set_margin_end(20);
                    foot.set_margin_top(12);
                    foot.set_margin_bottom(12);
                    list.append(&foot);
                    content.append(&widgets::scroll_plain(&list));
                }
            }
        })
    };
    render.replace(Some(r.clone()));
    let map_rc = map_view.1.clone();
    let here_marker: Rc<RefCell<Option<Marker>>> = Rc::new(RefCell::new(None));
    let busy = Rc::new(Cell::new(false));
    let l: Rc<dyn Fn()> = {
        let (state, render, map_rc, here_marker, busy) = (state.clone(), render.clone(), map_rc.clone(), here_marker.clone(), busy.clone());
        Rc::new(move || {
            if busy.replace(true) {
                return;
            }
            if location::is_off() {
                state.replace(NearbyState::LocationOff);
                busy.set(false);
                call(&render);
                return;
            }
            if !matches!(*state.borrow(), NearbyState::Found(_)) {
                state.replace(NearbyState::Locating);
                call(&render);
            }
            let (state, render, map_rc, here_marker, busy) = (state.clone(), render.clone(), map_rc.clone(), here_marker.clone(), busy.clone());
            rt::spawn_local(async move {
                let fix = location::current().await;
                let (lat, lon) = match fix {
                    Fix::At(a, b) => (a, b),
                    Fix::Off => {
                        state.replace(NearbyState::LocationOff);
                        busy.set(false);
                        call(&render);
                        return;
                    }
                    Fix::NoFix => {
                        state.replace(NearbyState::NoFix);
                        busy.set(false);
                        call(&render);
                        return;
                    }
                };
                MEMORY.with(|m| m.set(Some((lat, lon, map_rc.zoom().max(16.0)))));
                map_rc.go_to(lat, lon, map_rc.zoom().max(16.0));
                {
                    let mut hm = here_marker.borrow_mut();
                    match hm.as_ref() {
                        Some(m) => MapView::move_marker(m, lat, lon),
                        None => *hm = Some(map_rc.marker(lat, lon, &map::dot("me-dot", None, None), true)),
                    }
                }
                // De Lijn caps the list at 50 stops; the distance is your choice in Settings.
                let radius = prefs::load().nearby_radius;
                let r = rt::run(async move { delijn::stops_nearby(lat, lon, 50, radius).await }).await;
                state.replace(match r {
                    Ok(r) => {
                        let mut l: Vec<ApiNearbyStop> = r.stops.into_iter().filter(|s| s.is_de_lijn()).collect();
                        l.sort_by_key(|s| s.metres().unwrap_or(i64::MAX));
                        NearbyState::Found(l)
                    }
                    Err(e) => NearbyState::Failed(crate::api::humanize(&e)),
                });
                busy.set(false);
                call(&render);
            });
        })
    };
    locate.replace(Some(l.clone()));
    r();
    {
        let l = l.clone();
        refresh.connect_clicked(move |_| l());
    }
    // The map's own "my location" button finds you too.
    {
        let l = l.clone();
        map_view.2.connect_clicked(move |_| l());
    }
    // Looks straight away when location was allowed before; otherwise only after you tap the button.
    if prefs::load().location_allowed || crate::hook!("LIJNCTRL_FAKE_LOCATION").is_ok() {
        let (l, root2) = (l.clone(), root.clone());
        let done = Rc::new(Cell::new(false));
        root.connect_map(move |_| {
            if !done.replace(true) {
                l();
            }
        });
        let _ = root2;
    }
    {
        let r = r.clone();
        prefs::watch(&root, move |_| r());
    }
    root.append(&area);
    root.upcast()
}

/// The sheet's first height: with little height (the phone held sideways) at most 60 % of the map's, but never less than its
/// handle, title and buttons need.
fn first_height(sheet: &gtk::Box, area: &gtk::Overlay) -> i32 {
    let need = sheet.measure(gtk::Orientation::Vertical, area.width().max(sheet.measure(gtk::Orientation::Horizontal, -1).0)).0;
    (PEEK + widgets::BOTTOM_CLEARANCE).min(area.height() * 6 / 10).max(need).min(area.height())
}

/// How high the sheet can be pulled.
fn full_height(sheet: &gtk::Box, area: &gtk::Overlay) -> i32 {
    (area.height() * 85 / 100).max(first_height(sheet, area))
}

/// Opens the phone's location settings.
fn open_location_settings(win: &Window) {
    crate::ui::lock::expect_return();
    let _ = gtk::gio::Subprocess::newv(&[std::ffi::OsStr::new("gnome-control-center"), std::ffi::OsStr::new("location")], gtk::gio::SubprocessFlags::NONE);
    let _ = win;
}

/// De Lijn stops on the map: they load for the area on screen once you've zoomed in far enough; tap
/// one to open it. Returns the map widget, the map, and its "my location" button.
fn stop_map(win: &Window) -> (gtk::Overlay, Rc<MapView>, gtk::Button) {
    let map = MapView::new(true);
    let (lat, lon, zoom) = MEMORY.with(|m| m.get()).unwrap_or((map::FLANDERS.0, map::FLANDERS.1, 9.0));
    map.set_view(lat, lon, zoom);
    let overlay = map.overlay.clone();
    let chip = gtk::Box::builder().css_classes(["map-chip"]).halign(gtk::Align::Center).valign(gtk::Align::Start).margin_top(8).margin_start(16).margin_end(16).visible(false).build();
    let chip_label = gtk::Label::builder().wrap(true).justify(gtk::Justification::Center).build();
    let spinner = adw::Spinner::new();
    chip.append(&spinner);
    chip.append(&chip_label);
    overlay.add_overlay(&chip);
    let fab = gtk::Button::builder().icon_name("find-location-symbolic").tooltip_text(t("My location")).css_classes(["map-fab", "accent"]).halign(gtk::Align::End).valign(gtk::Align::End).margin_end(16).margin_bottom(16).build();
    overlay.add_overlay(&fab);
    let credit = map::credit();
    overlay.add_overlay(&credit);
    let stops: Rc<RefCell<HashMap<String, (ApiNearbyStop, Marker)>>> = Rc::new(RefCell::new(HashMap::new()));
    let order: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(vec![]));
    let generation = Rc::new(Cell::new(0u64));
    let load: Rc<dyn Fn()> = {
        let (map, chip, chip_label, spinner, stops, order, win) = (map.clone(), chip.clone(), chip_label.clone(), spinner.clone(), stops.clone(), order.clone(), win.clone());
        Rc::new(move || {
            let (lat, lon) = map.center();
            MEMORY.with(|m| m.set(Some((lat, lon, map.zoom()))));
            if map.zoom() < MIN_STOP_ZOOM {
                chip.set_visible(true);
                spinner.set_visible(false);
                chip_label.set_visible(true);
                chip_label.set_label(t("Zoom in to see stops"));
                return;
            }
            // Covers the visible area: half the screen's diagonal, within what De Lijn allows.
            let radius = (map::diagonal_metres(&map) / 2.0).clamp(300.0, 2000.0) as u32;
            chip.set_visible(true);
            spinner.set_visible(true);
            chip_label.set_visible(false);
            let (map, chip, chip_label, spinner, stops, order, win) = (map.clone(), chip.clone(), chip_label.clone(), spinner.clone(), stops.clone(), order.clone(), win.clone());
            rt::spawn_local(async move {
                let r = rt::run(async move { delijn::stops_nearby(lat, lon, 50, radius).await }).await;
                spinner.set_visible(false);
                match r {
                    Ok(r) => {
                        chip.set_visible(false);
                        for s in r.stops.into_iter().filter(|s| s.is_de_lijn()) {
                            if stops.borrow().contains_key(&s.id) {
                                continue;
                            }
                            let Some((a, b)) = s.coordinate.as_ref().and_then(|c| c.point()) else { continue };
                            let (w, k, n) = (win.clone(), s.key(), s.name.clone());
                            let m = map.marker(a, b, &map::dot("stop-marker", s.name.as_deref(), Some(Rc::new(move || crate::ui::stop::open(&w, k.clone(), n.clone())))), false);
                            order.borrow_mut().push(s.id.clone());
                            stops.borrow_mut().insert(s.id.clone(), (s, m));
                        }
                        // Keeps the map light: only the most recent few hundred stops stay as markers.
                        while order.borrow().len() > 400 {
                            let id = order.borrow_mut().remove(0);
                            if let Some((_, m)) = stops.borrow_mut().remove(&id) {
                                map.remove_marker(&m, false);
                            }
                        }
                    }
                    Err(e) => {
                        chip_label.set_visible(true);
                        chip_label.set_label(&crate::api::humanize(&e));
                    }
                }
            });
        })
    };
    // Stops for the area on screen, a moment after the map stops moving.
    {
        let (load, generation) = (load.clone(), generation.clone());
        map.connect_moved(move || {
            let g = generation.get() + 1;
            generation.set(g);
            let (load, generation) = (load.clone(), generation.clone());
            glib::timeout_add_local_once(std::time::Duration::from_millis(600), move || {
                if generation.get() == g {
                    load();
                }
            });
        });
    }
    glib::idle_add_local_once(move || load());
    (overlay, map, fab)
}

/// Every departure from the stops around you in one list, soonest first, with the stop each one
/// leaves from and how far away it is; refreshed every 30 seconds.
fn departures_board(win: &Window, stops: &[ApiNearbyStop]) -> gtk::Box {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.set_vexpand(true);
    let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
    list.append(&widgets::loading());
    root.append(&widgets::scroll_plain(&list));
    let closest: Vec<ApiNearbyStop> = stops.iter().take(BOARD_STOPS).cloned().collect();
    let keys: Vec<StopKey> = closest.iter().map(|s| s.key()).collect();
    let data: Rc<RefCell<Option<(Vec<Departure>, HashMap<String, Vec<Disruption>>, Option<String>)>>> = Rc::new(RefCell::new(None));
    let render: Rc<dyn Fn()> = {
        let (win, list, data, closest) = (win.clone(), list.clone(), data.clone(), closest.clone());
        Rc::new(move || {
            let Some((rows, aff, failed)) = data.borrow().clone() else { return };
            widgets::clear(&list);
            if rows.is_empty() {
                let l = widgets::text(failed.as_deref().unwrap_or(t("No departures coming up")), &["dim-label"]);
                l.set_margin_start(20);
                l.set_margin_top(16);
                list.append(&l);
                return;
            }
            let p = prefs::load();
            let now = time::now();
            for d in &rows {
                let open: Option<Rc<dyn Fn()>> = d.trip.as_ref().map(|_| {
                    let (w, d) = (win.clone(), d.clone());
                    Rc::new(move || crate::ui::trip::open_departure(&w, &d)) as Rc<dyn Fn()>
                });
                let info = d.line_key().and_then(|k| lines::get(&k));
                list.append(&transit::departure_row(d, info.as_ref(), now, p.clock_times(), true, aff.get(&d.match_key()).map(|v| v.as_slice()).unwrap_or(&[]), open));
                if let Some(s) = d.stop.as_ref().and_then(|n| closest.iter().find(|s| &s.id == n)) {
                    let text = [s.name.clone(), s.metres().map(|m| f("{a0} m", &[("a0", &m)]))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
                    let l = gtk::Label::builder().label(text).xalign(0.0).css_classes(["departure-sub"]).ellipsize(gtk::pango::EllipsizeMode::End).margin_start(16 + 54).margin_bottom(6).build();
                    list.append(&l);
                }
            }
        })
    };
    let render = widgets::gently(render);
    let load: Rc<dyn Fn()> = {
        let (data, render, keys) = (data.clone(), render.clone(), keys.clone());
        Rc::new(move || {
            let (data, render, keys) = (data.clone(), render.clone(), keys.clone());
            let language = prefs::load().message_language_key().to_string();
            rt::spawn_local(async move {
                let r = rt::run(async move {
                    let live = delijn::realtime_many(&keys, 5).await;
                    let failed = live.as_ref().err().map(crate::api::humanize);
                    let by_number: HashMap<String, Vec<Departure>> = live.map(|l| l.iter().flat_map(departures::by_stop).collect()).unwrap_or_default();
                    let merged = futures_util::future::join_all(keys.iter().map(|k| {
                        let l = by_number.get(&k.number).cloned().unwrap_or_default();
                        async move { repo::top_up(k, l, 5).await.into_iter().map(|d| d.with_stop(&k.number)).collect::<Vec<_>>() }
                    }))
                    .await;
                    let mut all: Vec<Departure> = merged.into_iter().flatten().collect();
                    let now = time::now();
                    all.retain(|d| d.time() >= now - 30);
                    let mut seen = std::collections::HashSet::new();
                    all.retain(|d| seen.insert(d.match_key()));
                    all.sort_by_key(|d| d.time());
                    all.truncate(40);
                    lines::ensure(all.iter().filter_map(|d| d.line_key()).collect()).await;
                    // Each stop's own disruptions; line-wide ones are on the stop and trip pages.
                    let aff = futures_util::future::join_all(keys.iter().map(|k| {
                        let here: Vec<Departure> = all.iter().filter(|d| d.stop.as_deref() == Some(k.number.as_str())).cloned().collect();
                        let (k, language) = (k.clone(), language.clone());
                        async move { if here.is_empty() { HashMap::new() } else { repo::for_departures(k, here, language, false).await } }
                    }))
                    .await
                    .into_iter()
                    .flatten()
                    .collect();
                    let failed = if all.is_empty() { failed } else { None };
                    (all, aff, failed)
                })
                .await;
                data.replace(Some(r));
                render();
            });
        })
    };
    load();
    {
        let load = load.clone();
        widgets::every(&root, 30, move || load());
    }
    {
        let render = render.clone();
        transit::tick_now(&root, move || render());
    }
    root
}
