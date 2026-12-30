// SPDX-License-Identifier: GPL-3.0-only
//! One bus or tram run (TripScreen.kt): every stop with times, live while it's on the road; the stop
//! you came from highlighted; its line's disruptions; a map with the vehicle live; "Alert me" before
//! it leaves your stop; and Share.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;

use crate::alerts::{self, timing, BusAlertRequest};
use crate::api::delijn::{self, ApiStop, ApiTrip, LineKey, StopKey};
use crate::api::departures::{self, Departure, Disruption};
use crate::api::gtfs::LiveTarget;
use crate::api::transitous::{Journey, JourneyLeg, LatLon, LegMode};
use crate::data::{lines, prefs};
use crate::i18n::{f, t};
use crate::ui::route_map::{MapStop, Options, RouteMap};
use crate::ui::window::Window;
use crate::ui::{transit, widgets};
use crate::{repo, rt, time};

#[derive(Clone)]
struct TripStop {
    number: String,
    name: String,
    town: Option<String>,
    scheduled: Option<i64>,
    predicted: Option<i64>,
    cancelled: bool,
}

impl TripStop {
    fn time(&self) -> Option<i64> {
        self.predicted.or(self.scheduled)
    }
}

#[derive(Default)]
struct State {
    planned: Option<ApiTrip>,
    names: HashMap<String, ApiStop>,
    live: Option<ApiTrip>,
    error: Option<String>,
    updated: Option<i64>,
    disruptions: Vec<Disruption>,
    show_map: bool,
}

/// Opens the trip a departure belongs to, when De Lijn said which trip it is.
pub fn open_departure(win: &Window, d: &Departure) {
    let (Some(line), Some(trip), Some(dir), Some(date)) = (d.line_key(), d.trip.clone(), d.direction.clone(), d.service_date.clone()) else { return };
    open(win, line, dir, trip, date, d.stop.clone());
}

/// The text a shared departure gets: line, destination, stop and time (Belgian time), live or not,
/// and the date when it isn't today.
fn share_text(line_label: &str, destination: Option<&str>, stop: Option<&TripStop>) -> String {
    let to = destination.filter(|d| !d.trim().is_empty()).map(str::to_string).unwrap_or_else(|| t("Unknown destination").into());
    let head = f("Line {a0} to {a1}", &[("a0", &line_label), ("a1", &to)]);
    let Some(s) = stop else { return head };
    let Some(at) = s.time() else { return head };
    let day = time::local(at).date;
    let when = if day == time::today() { time::clock(at) } else { f("{a0} at {a1}", &[("a0", &time::long_date(day)), ("a1", &time::clock(at))]) };
    let status = if s.cancelled { t("cancelled") } else if s.predicted.is_some() { t("live time") } else { t("timetable time") };
    f("{a0}, from {a1} at {a2} ({a3})", &[("a0", &head), ("a1", &s.name), ("a2", &when), ("a3", &status)])
}

pub fn open(win: &Window, line: LineKey, direction: String, trip: String, date: String, from_stop: Option<String>) {
    let service = time::Date::parse(&date).unwrap_or_else(time::today);
    let state = Rc::new(RefCell::new(State::default()));
    let stack = gtk::Stack::new();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_bottom(32);
    let scroll = widgets::scroll(&body);
    stack.add_named(&scroll, Some("list"));
    let (page, header) = widgets::page(t("Trip"), &stack);
    let map_btn = widgets::icon_button("lijn-map-symbolic", t("Show map"), |_| {});
    map_btn.set_visible(false);
    let share_btn = widgets::icon_button("lijn-share-symbolic", t("Share departure"), |_| {});
    share_btn.set_visible(false);
    let alert_btn = widgets::icon_button("lijn-bell-symbolic", t("Alert me"), |_| {});
    alert_btn.set_visible(false);
    header.pack_end(&map_btn);
    header.pack_end(&share_btn);
    header.pack_end(&alert_btn);
    let today = time::today();
    let runs_now = service == today || service == today.plus(-1);

    let stops_of = {
        let state = state.clone();
        move || -> Vec<TripStop> {
            let s = state.borrow();
            let live: HashMap<String, &crate::api::delijn::ApiPassage> = s.live.as_ref().map(|l| l.passages.iter().filter_map(|p| p.stop_number.clone().map(|n| (n, p))).collect()).unwrap_or_default();
            s.planned
                .as_ref()
                .map(|p| {
                    p.passages
                        .iter()
                        .filter_map(|p| {
                            let number = p.stop_number.clone()?;
                            let l = live.get(&number);
                            let stop = s.names.get(&number);
                            Some(TripStop {
                                name: stop.and_then(|x| x.name.clone().or(x.long_name.clone())).unwrap_or_else(|| number.clone()),
                                town: stop.and_then(|x| x.municipality.clone()),
                                scheduled: time::parse_local(p.scheduled.as_deref()),
                                predicted: l.and_then(|l| time::parse_local(l.realtime.as_deref())),
                                cancelled: l.is_some_and(|l| l.statuses.iter().any(|x| x.eq_ignore_ascii_case("GESCHRAPT"))),
                                number,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default()
        }
    };
    let stops_of = Rc::new(stops_of);
    let destination = {
        let state = state.clone();
        move || -> Option<String> {
            let s = state.borrow();
            s.planned.as_ref().and_then(|p| p.destination.clone().or(p.place_destination.clone())).or_else(|| s.live.as_ref().and_then(|l| l.destination.clone()))
        }
    };
    let destination = Rc::new(destination);
    let line_label = {
        let line = line.clone();
        move || lines::get(&line).map(|i| i.public_number).unwrap_or_else(|| line.line.clone())
    };
    let line_label = Rc::new(line_label);
    let alert_req = {
        let (line, direction, trip, from_stop, state, destination, line_label) = (line.clone(), direction.clone(), trip.clone(), from_stop.clone(), state.clone(), destination.clone(), line_label.clone());
        move |minutes: i64| -> Option<BusAlertRequest> {
            let stop = from_stop.clone()?;
            Some(BusAlertRequest {
                entity: line.entity.clone(),
                stop_name: state.borrow().names.get(&stop).and_then(|s| s.name.clone()).unwrap_or_else(|| stop.clone()),
                stop,
                line: line.line.clone(),
                line_label: line_label(),
                direction: direction.clone(),
                trip: trip.clone(),
                destination: destination().unwrap_or_default(),
                minutes_before: minutes,
            })
        }
    };
    let alert_req = Rc::new(alert_req);

    let scroll_once = Rc::new(std::cell::Cell::new(false));
    let render: Rc<dyn Fn()> = {
        let (win, state, body, page, line, direction, trip, from_stop, stops_of, destination, map_btn, share_btn, alert_btn, alert_req, scroll, scroll_once) =
            (win.clone(), state.clone(), body.clone(), page.clone(), line.clone(), direction.clone(), trip.clone(), from_stop.clone(), stops_of.clone(), destination.clone(), map_btn.clone(), share_btn.clone(), alert_btn.clone(), alert_req.clone(), scroll.clone(), scroll_once.clone());
        Rc::new(move || {
            widgets::clear(&body);
            let st = state.borrow();
            page.set_title(&destination().unwrap_or_else(|| t("Trip").into()));
            let now = time::now();
            let stops = stops_of();
            let my_time = stops.iter().find(|s| Some(&s.number) == from_stop.as_ref()).and_then(|s| s.time());
            let alert_set = alert_req(0).and_then(|r| alerts::find_alert(&r));
            alert_btn.set_visible(from_stop.is_some() && runs_now && st.planned.is_some() && (alert_set.is_some() || my_time.is_some_and(|m| m > now)));
            alert_btn.set_icon_name(if alert_set.is_some() { "lijn-bell-active-symbolic" } else { "lijn-bell-symbolic" });
            if alert_set.is_some() {
                alert_btn.add_css_class("accent-text");
            } else {
                alert_btn.remove_css_class("accent-text");
            }
            share_btn.set_visible(st.planned.is_some());
            map_btn.set_visible(stops.iter().filter(|s| st.names.get(&s.number).and_then(|n| n.point()).is_some()).count() >= 2);
            map_btn.set_icon_name(if st.show_map { "view-list-symbolic" } else { "lijn-map-symbolic" });
            map_btn.set_tooltip_text(Some(if st.show_map { t("Show list") } else { t("Show map") }));
            if let Some(e) = &st.error {
                let (w, l, d, tr, dt, fs) = (win.clone(), line.clone(), direction.clone(), trip.clone(), service.to_string(), from_stop.clone());
                let p = page.clone();
                body.append(&widgets::empty_with_button("dialog-warning-symbolic", t("Couldn't load this"), Some(e), t("Retry"), move || {
                    w.pop();
                    let _ = &p;
                    open(&w, l.clone(), d.clone(), tr.clone(), dt.clone(), fs.clone());
                }));
                return;
            }
            if st.planned.is_none() {
                body.append(&widgets::loading());
                return;
            }
            // The line: badge and description, trip number, day, on the road.
            let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            head.set_margin_start(20);
            head.set_margin_end(20);
            head.set_margin_top(8);
            head.set_margin_bottom(8);
            head.append(&transit::key_badge(&line, true, 44));
            let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
            col.set_hexpand(true);
            let info = lines::get(&line);
            col.append(&widgets::text(&info.as_ref().and_then(|i| i.description.clone()).unwrap_or_else(|| f("Line {a0}", &[("a0", &info.as_ref().map(|i| i.public_number.clone()).unwrap_or(line.line.clone()))])), &[]));
            let sub = [Some(f("Trip {a0}", &[("a0", &trip)])), if service != time::today() { Some(time::day(service.start())) } else { None }, st.live.as_ref().map(|_| t("On the road").to_string())].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            col.append(&widgets::text(&sub, &["dim-label", "caption"]));
            head.append(&col);
            let (w, l, d) = (win.clone(), line.clone(), direction.clone());
            body.append(&widgets::row_button(&head, move || crate::ui::line::open(&w, l.clone(), Some(d.clone()))));
            for dis in &st.disruptions {
                let b = widgets::card(&transit::disruption_banner(dis), false);
                b.set_margin_start(20);
                b.set_margin_end(20);
                b.set_margin_top(4);
                b.set_margin_bottom(4);
                body.append(&b);
            }
            let n = stops.len();
            let mut mine_row: Option<gtk::Widget> = None;
            for (i, s) in stops.iter().enumerate() {
                let passed = s.time().is_some_and(|x| x < now - 30);
                let mine = Some(&s.number) == from_stop.as_ref();
                let row = stop_row(s, i == 0, i + 1 == n, passed, mine);
                let (w, k, name) = (win.clone(), StopKey::new(line.entity.clone(), s.number.clone()), s.name.clone());
                let b = widgets::row_button(&row, move || crate::ui::stop::open(&w, k.clone(), Some(name.clone())));
                if mine {
                    mine_row = Some(b.clone().upcast());
                }
                body.append(&b);
            }
            let foot = gtk::Box::new(gtk::Orientation::Vertical, 4);
            foot.set_margin_start(22);
            foot.set_margin_end(22);
            foot.set_margin_top(12);
            if let Some(u) = st.updated {
                foot.append(&transit::updated_line(u));
            }
            foot.append(&widgets::text(if st.live.is_some() { t("Times in colour are live predictions for this trip; the others are the timetable.") } else { t("De Lijn has no live data for this trip right now, so these are the timetable's times.") }, &["dim-label", "caption"]));
            body.append(&foot);
            // Opens at your stop.
            if let Some(r) = mine_row.filter(|_| !scroll_once.get()) {
                scroll_once.set(true);
                let sc = scroll.clone();
                gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || {
                    if let Some(p) = r.compute_point(&sc.child().unwrap(), &gtk::graphene::Point::new(0.0, 0.0)) {
                        // (Its place is counted from what is in view.)
                        let adj = sc.vadjustment();
                        adj.set_value((adj.value() + p.y() as f64 - 60.0).max(0.0));
                    }
                });
            }
        })
    };
    let render = widgets::gently(render);

    // The trip itself and the names of its stops: once.
    {
        let (state, render, line, direction, trip) = (state.clone(), render.clone(), line.clone(), direction.clone(), trip.clone());
        rt::spawn_local(async move {
            let r = rt::run(async move {
                let (tr, route) = futures_util::join!(delijn::trip(&line, &direction, &trip, service), delijn::line_stops(&line, &direction));
                let tr = tr?.trips.into_iter().next();
                let mut names: HashMap<String, ApiStop> = route.unwrap_or_default().into_iter().map(|s| (s.number.clone(), s)).collect();
                // Stops of this run that aren't on the line's usual route: looked up by number.
                let missing: Vec<String> = tr.as_ref().map(|t| t.passages.iter().filter_map(|p| p.stop_number.clone()).filter(|n| !names.contains_key(n)).collect()).unwrap_or_default();
                for group in missing.chunks(20) {
                    let keys: Vec<StopKey> = group.iter().map(|n| StopKey::new(line.entity.clone(), n.clone())).collect();
                    if let Ok(list) = delijn::stops(&keys).await {
                        for s in list {
                            names.insert(s.number.clone(), s);
                        }
                    }
                }
                lines::ensure(vec![line.clone()]).await;
                anyhow::Ok((tr, names))
            })
            .await;
            {
                let mut s = state.borrow_mut();
                match r {
                    Ok((tr, names)) => {
                        s.planned = Some(tr.unwrap_or_default());
                        s.names = names;
                    }
                    Err(e) => s.error = Some(crate::api::humanize(&e)),
                }
            }
            render();
        });
    }
    // Disruptions on this line direction, and those at your stop that name this line (or the whole stop).
    {
        let (state, render, line, direction, from_stop) = (state.clone(), render.clone(), line.clone(), direction.clone(), from_stop.clone());
        let language = prefs::load().message_language_key().to_string();
        rt::spawn_local(async move {
            let list = rt::run(async move {
                let mut out: Vec<Disruption> = repo::on_line(line.clone(), direction.clone()).await.iter().map(|d| departures::localized(d, &language)).collect();
                if let Some(s) = from_stop {
                    out.extend(repo::at_stop(StopKey::new(line.entity.clone(), s)).await.iter().map(|d| departures::localized(d, &language)).filter(|d| if d.directions.is_empty() { d.lines.is_empty() } else { d.affects_line(&line, Some(&direction)) }));
                }
                let mut seen = std::collections::HashSet::new();
                out.retain(|d| seen.insert(d.identity()));
                lines::ensure(out.iter().flat_map(|d| d.lines.clone()).collect()).await;
                out
            })
            .await;
            state.borrow_mut().disruptions = list;
            render();
        });
    }
    // Live predictions while the trip runs today (or after midnight on yesterday's service day).
    if runs_now {
        let (state, render, line, direction, trip) = (state.clone(), render.clone(), line.clone(), direction.clone(), trip.clone());
        let load: Rc<dyn Fn()> = Rc::new(move || {
            let (state, render, line, direction, trip) = (state.clone(), render.clone(), line.clone(), direction.clone(), trip.clone());
            rt::spawn_local(async move {
                if let Ok(r) = rt::run(async move { delijn::line_realtime(&line, &direction).await }).await {
                    let mut s = state.borrow_mut();
                    s.live = r.trips.into_iter().find(|x| x.trip.as_deref() == Some(trip.as_str()));
                    s.updated = Some(time::now());
                }
                if !state.borrow().show_map {
                    render();
                }
            });
        });
        load();
        widgets::every(&body, crate::ui::stops::REFRESH_S, move || load());
    }
    {
        let render = render.clone();
        transit::tick_now(&body, move || render());
    }
    // The map: built from the timetable only, with every stop and the vehicle live.
    {
        let (win, state, stack, line, trip, render) = (win.clone(), state.clone(), stack.clone(), line.clone(), trip.clone(), render.clone());
        map_btn.connect_clicked(move |_| {
            let show = !state.borrow().show_map;
            state.borrow_mut().show_map = show;
            if show && stack.child_by_name("map").is_none() {
                let st = state.borrow();
                let info = lines::get(&line);
                let ordered: Vec<(String, String, Option<LatLon>, Option<i64>)> = st
                    .planned
                    .as_ref()
                    .map(|p| {
                        p.passages
                            .iter()
                            .filter_map(|p| {
                                let n = p.stop_number.clone()?;
                                let s = st.names.get(&n);
                                let name = s.and_then(|x| x.name.clone().or(x.long_name.clone())).unwrap_or_else(|| n.clone());
                                let pos = s.and_then(|x| x.point()).map(|(a, b)| LatLon { lat: a, lon: b });
                                Some((n, name, pos, time::parse_local(p.scheduled.as_deref())))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let with_pos: Vec<&(String, String, Option<LatLon>, Option<i64>)> = ordered.iter().filter(|x| x.2.is_some()).collect();
                if with_pos.len() >= 2 {
                    let first = with_pos[0];
                    let last = with_pos[with_pos.len() - 1];
                    let mut leg = JourneyLeg::blank(if info.as_ref().is_some_and(|i| i.is_tram()) { LegMode::Tram } else { LegMode::Bus }, &first.1, &last.1, first.3.unwrap_or_else(time::now), last.3.unwrap_or_else(time::now));
                    leg.badge = Some(info.as_ref().map(|i| i.public_number.clone()).unwrap_or(line.line.clone()));
                    leg.line = Some(line.clone());
                    leg.trip = Some(trip.clone());
                    leg.from_stop = Some(StopKey::new(line.entity.clone(), first.0.clone()));
                    leg.to_stop = Some(StopKey::new(line.entity.clone(), last.0.clone()));
                    leg.path = with_pos.iter().map(|x| x.2.unwrap()).collect();
                    let extra: Vec<MapStop> = with_pos.iter().map(|x| MapStop { point: x.2.unwrap(), name: x.1.clone(), stop: Some(StopKey::new(line.entity.clone(), x.0.clone())) }).collect();
                    let target = LiveTarget { stops: ordered.iter().filter_map(|x| x.3.map(|tm| (x.0.clone(), tm))).collect(), trip_number: Some(trip.clone()) };
                    let j = Journey { legs: vec![leg], source: "trip".into() };
                    let rm = RouteMap::new(&win, &j, Options { interactive: true, extra_stops: extra, live_targets: Some(vec![if runs_now { Some(target) } else { None }]), focus_on_bus: true, ..Default::default() });
                    stack.add_named(&rm.widget, Some("map"));
                }
            }
            stack.set_visible_child_name(if show && stack.child_by_name("map").is_some() { "map" } else { "list" });
            render();
        });
    }
    {
        let (win, stops_of, destination, line_label, from_stop) = (win.clone(), stops_of.clone(), destination.clone(), line_label.clone(), from_stop.clone());
        share_btn.connect_clicked(move |_| {
            let stops = stops_of();
            let stop = stops.iter().find(|s| Some(&s.number) == from_stop.as_ref()).or_else(|| stops.iter().find(|s| s.time().is_some()));
            let text = share_text(&line_label(), destination().as_deref(), stop);
            share(&win, &text);
        });
    }
    {
        let (win, stops_of, from_stop, alert_req, render, state) = (win.clone(), stops_of.clone(), from_stop.clone(), alert_req.clone(), render.clone(), state.clone());
        alert_btn.connect_clicked(move |_| {
            let stops = stops_of();
            let mine = stops.iter().find(|s| Some(&s.number) == from_stop.as_ref()).cloned();
            let stop_name = from_stop.as_ref().and_then(|n| state.borrow().names.get(n).and_then(|s| s.name.clone())).or(from_stop.clone()).unwrap_or_default();
            ask_alert(&win, &stop_name, mine, alert_req.clone(), render.clone());
        });
    }
    {
        let render = render.clone();
        alerts::watch(&body, move || render());
    }
    render();
    win.push(&page);
    // For tests on a device: LIJNCTRL_TEST_ALERT=2 sets an alert this many minutes before the bus leaves your stop.
    if let Some(m) = crate::hook!("LIJNCTRL_TEST_ALERT").ok().and_then(|m| m.parse::<i64>().ok()) {
        let (stops_of, from_stop, alert_req, render) = (stops_of.clone(), from_stop.clone(), alert_req.clone(), render.clone());
        gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(5), move || {
            let mine = stops_of().into_iter().find(|s| Some(&s.number) == from_stop.as_ref());
            if let (Some(r), Some(at)) = (alert_req(m), mine.as_ref().and_then(|x| x.time())) {
                alerts::set_alert(r, at, mine.as_ref().is_some_and(|x| x.predicted.is_some()));
                render();
            }
        });
    }
    // For tests on a device: LIJNCTRL_SHOW_MAP=1 opens trip and line pages on their map.
    if crate::hook!("LIJNCTRL_SHOW_MAP").is_ok() {
        gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(3), move || map_btn.emit_clicked());
    }
}

/// "Share departure": Phosh has no share sheet, so the text goes to the clipboard, ready to paste.
pub fn share(win: &Window, text: &str) {
    win.widget().clipboard().set_text(text);
    win.toast(t("Copied"));
}

/// "Alert me": a notification a few minutes before this bus leaves your stop.
fn ask_alert(win: &Window, stop_name: &str, mine: Option<TripStop>, req: Rc<dyn Fn(i64) -> Option<BusAlertRequest>>, render: Rc<dyn Fn()>) {
    let d = adw::AlertDialog::new(Some(t("Alert me")), Some(&f("Get a notification this many minutes before this bus leaves {a0}. Shortly before, LijnCtrl checks its live time and moves the alert if the bus is late or early.", &[("a0", &stop_name)])));
    let b = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let now = time::now();
    let existing = req(0).and_then(|r| alerts::find_alert(&r));
    if let Some(a) = &existing {
        b.append(&widgets::text(&f("An alert is set for {a0} ({a1} minutes before).", &[("a0", &time::clock(timing::alert_time(a.departure_sec, a.request.minutes_before))), ("a1", &a.request.minutes_before)]), &["accent-text"]));
        let cancel = widgets::secondary(t("Cancel alert"), None, |_| {});
        let (w, req, d2, render) = (win.clone(), req.clone(), d.clone(), render.clone());
        cancel.connect_clicked(move |_| {
            d2.close();
            let saved = req(0).is_none_or(|r| alerts::cancel_alert(&r));
            w.toast(if saved { t("Alert cancelled") } else { t("The alert is off, but that couldn't be saved. Is this phone's storage full?") });
            render();
        });
        b.append(&cancel);
    }
    let left = mine.as_ref().and_then(|m| m.time()).map(|x| timing::minutes_left(now, x)).unwrap_or(0);
    let options: Vec<i64> = [2, 5, 10, 15, 20, 30].into_iter().filter(|m| *m < left).collect();
    b.append(&widgets::text(if options.is_empty() { t("This bus leaves too soon for an alert.") } else { t("Phosh may deliver the alert a little late while the phone sleeps; it always says how long is really left.") }, &["dim-label", "caption"]));
    for m in options {
        let btn = widgets::secondary(&f("{a0} minutes before", &[("a0", &m)]), None, |_| {});
        let (w, req, d2, render, mine) = (win.clone(), req.clone(), d.clone(), render.clone(), mine.clone());
        btn.connect_clicked(move |_| {
            d2.close();
            let (Some(r), Some(at)) = (req(m), mine.as_ref().and_then(|x| x.time())) else { return };
            if !alerts::set_alert(r, at, mine.as_ref().is_some_and(|x| x.predicted.is_some())) {
                w.toast(t("The alert wasn't set: it couldn't be saved. Is this phone's storage full?"));
                render();
                return;
            }
            w.toast(&f("Alert set for {a0}, {a1} minutes before the bus leaves.", &[("a0", &time::clock(timing::alert_time(at, m))), ("a1", &m)]));
            render();
        });
        b.append(&btn);
    }
    d.set_extra_child(Some(&b));
    d.add_response("cancel", t("Cancel"));
    d.set_close_response("cancel");
    d.present(Some(win.widget()));
}

/// One stop of the trip: the route line with a dot (bigger for your stop), name, town and time.
fn stop_row(s: &TripStop, first: bool, last: bool, passed: bool, mine: bool) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.set_margin_start(20);
    row.set_margin_end(20);
    row.set_size_request(-1, 52);
    if passed && !mine {
        row.add_css_class("passed");
    }
    row.append(&route_line(first, last, mine, passed));
    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    col.set_hexpand(true);
    col.set_valign(gtk::Align::Center);
    col.set_margin_top(8);
    col.set_margin_bottom(8);
    let name = gtk::Label::builder().label(&s.name).xalign(0.0).wrap(true).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).build();
    if mine {
        name.add_css_class("mine");
    }
    if s.cancelled {
        name.add_css_class("strike");
    }
    col.append(&name);
    let sub = [s.town.clone(), if mine { Some(t("Your stop").to_string()) } else { None }].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    if !sub.is_empty() {
        col.append(&gtk::Label::builder().label(sub).xalign(0.0).css_classes(["dim-label", "caption"]).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).build());
    }
    row.append(&col);
    let right = gtk::Box::new(gtk::Orientation::Vertical, 0);
    right.set_valign(gtk::Align::Center);
    if s.cancelled {
        right.append(&gtk::Label::builder().label(t("Cancelled")).css_classes(["error-text"]).xalign(1.0).build());
    } else if let Some(at) = s.time() {
        let l = gtk::Label::builder().label(time::clock(at)).css_classes(["leg-time", "numeric"]).xalign(1.0).build();
        if s.predicted.is_some() {
            l.add_css_class("accent-text");
        }
        right.append(&l);
        if let (Some(p), Some(sc)) = (s.predicted, s.scheduled) {
            let delay = ((p - sc) as f64 / 60.0).round() as i64;
            if delay != 0 {
                let dl = gtk::Label::builder().label(if delay > 0 { f("+{a0} min late", &[("a0", &delay)]) } else { f("{a0} min early", &[("a0", &-delay)]) }).css_classes(["caption"]).xalign(1.0).build();
                dl.add_css_class(if delay >= 3 { "error-text" } else { "dim-label" });
                right.append(&dl);
            }
        }
    }
    row.append(&right);
    row
}

/// The vertical route line with a stop dot, drawn in the accent colour.
pub fn route_line(first: bool, last: bool, big: bool, faded: bool) -> gtk::DrawingArea {
    let da = gtk::DrawingArea::builder().content_width(24).vexpand(true).build();
    crate::theme::redraw_on_change(&da);
    da.set_draw_func(move |_, cr, w, h| {
        let a = crate::theme::palette().accent_text_rgba();
        let alpha = if faded { 0.35 } else { 0.8 };
        let (x, y) = (w as f64 / 2.0, h as f64 / 2.0);
        cr.set_source_rgba(a.red() as f64, a.green() as f64, a.blue() as f64, alpha);
        cr.set_line_width(4.0);
        if !first {
            cr.move_to(x, 0.0);
            cr.line_to(x, y);
        }
        if !last {
            cr.move_to(x, y);
            cr.line_to(x, h as f64);
        }
        let _ = cr.stroke();
        let r = if big { 8.0 } else { 5.0 };
        let dark = adw::StyleManager::default().is_dark();
        if big {
            cr.set_source_rgb(a.red() as f64, a.green() as f64, a.blue() as f64);
        } else if dark {
            cr.set_source_rgb(0x11 as f64 / 255.0, 0x12 as f64 / 255.0, 0x15 as f64 / 255.0);
        } else {
            cr.set_source_rgb(1.0, 1.0, 1.0);
        }
        cr.arc(x, y, r, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
        cr.set_source_rgba(a.red() as f64, a.green() as f64, a.blue() as f64, alpha);
        cr.set_line_width(2.5);
        cr.arc(x, y, r, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();
    });
    da
}
