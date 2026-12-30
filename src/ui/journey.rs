// SPDX-License-Identifier: GPL-3.0-only
//! One route, leg by leg (JourneyScreen.kt): walks (handed to a map app for walking directions), each
//! ride with where to get on and off, trip guidance, and the route on a map (RouteMap.kt's screen).

use std::rc::Rc;

use adw::prelude::*;

use crate::alerts;
use crate::api::transitous::{Journey, JourneyLeg, SOURCE};
use crate::i18n::{f, p, t};
use crate::ui::route_map::{leg_badge_info, Options, RouteMap};
use crate::ui::window::Window;
use crate::ui::{transit, widgets};
use crate::time;

fn gone(win: &Window, title: &str) {
    let v = widgets::empty("lijn-directions-symbolic", t("Route not available"), Some(t("Plan the route again on the Plan tab.")));
    let (page, _) = widgets::page(title, &v);
    win.push(&page);
}

/// Opens the end of a walk in a map app (MapsCtrl or any app for geo: links) for walking directions.
fn walk_in_map_app(win: &Window, lat: f64, lon: f64, name: &str) {
    let uri = format!("geo:{lat:.6},{lon:.6}?q={lat:.6},{lon:.6}({})", gtk::glib::Uri::escape_string(name, None, false));
    crate::ui::lock::expect_return();
    let w = win.clone();
    gtk::UriLauncher::new(&uri).launch(Some(win.widget()), gtk::gio::Cancellable::NONE, move |r| {
        if r.is_err() {
            w.toast(t("No map app to open this in. Install MapsCtrl for walking directions."));
        }
    });
}

fn walk_leg(win: &Window, leg: &JourneyLeg) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.set_margin_start(8);
    row.set_margin_end(8);
    row.append(&gtk::Image::builder().icon_name("lijn-walk-symbolic").css_classes(["dim-label"]).build());
    let text = [Some(f("Walk {a0} min to {a1}", &[("a0", &leg.minutes()), ("a1", &leg.to_name)])), leg.distance_metres.filter(|d| *d > 0).map(|d| f("{a0} m", &[("a0", &d)]))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let l = widgets::text(&text, &["dim-label"]);
    l.set_hexpand(true);
    row.append(&l);
    if let Some(end) = leg.path.last().filter(|p| p.lat != 0.0 || p.lon != 0.0).copied() {
        let (w, name) = (win.clone(), leg.to_name.clone());
        row.append(&widgets::icon_button("lijn-map-symbolic", t("Walk there with MapsCtrl"), move |_| walk_in_map_app(&w, end.lat, end.lon, &name)));
    }
    row
}

fn stop_line(time_text: &str, scheduled: Option<String>, text: &str, extra: Option<String>, on: Option<Rc<dyn Fn()>>) -> gtk::Widget {
    let large = transit::large_text();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, if large { 8 } else { 0 });
    row.set_margin_start(16);
    row.set_margin_end(16);
    row.set_margin_top(8);
    row.set_margin_bottom(8);
    let tcol = gtk::Box::new(gtk::Orientation::Vertical, 0);
    tcol.set_size_request(56, -1);
    tcol.append(&gtk::Label::builder().label(time_text).css_classes(["leg-time", "numeric"]).xalign(0.0).build());
    if let Some(s) = scheduled {
        tcol.append(&gtk::Label::builder().label(s).css_classes(["dim-label", "caption", "strike"]).xalign(0.0).build());
    }
    row.append(&tcol);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    col.set_hexpand(true);
    col.append(&gtk::Label::builder().label(text).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(if large { 4 } else { 2 }).ellipsize(gtk::pango::EllipsizeMode::End).build());
    if let Some(e) = extra {
        col.append(&gtk::Label::builder().label(e).xalign(0.0).css_classes(["dim-label", "caption"]).build());
    }
    row.append(&col);
    match on {
        Some(cb) => {
            row.append(&gtk::Image::builder().icon_name("go-next-symbolic").pixel_size(14).css_classes(["dim-label"]).build());
            widgets::row_button(&row, move || cb()).upcast()
        }
        None => row.upcast(),
    }
}

fn ride_leg(win: &Window, leg: &JourneyLeg) -> gtk::Box {
    let c = gtk::Box::new(gtk::Orientation::Vertical, 0);
    c.add_css_class("ctrl-card");
    c.set_overflow(gtk::Overflow::Hidden);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    head.set_margin_start(16);
    head.set_margin_end(16);
    head.set_margin_top(12);
    head.set_margin_bottom(8);
    if transit::large_text() {
        // (Beside "L 3021" the name of the place had no room: the page was wider than the screen.)
        head.set_orientation(gtk::Orientation::Vertical);
        head.set_spacing(6);
    }
    head.append(&transit::line_badge(leg_badge_info(leg).as_ref(), leg.badge.as_deref().unwrap_or("?"), true, 44));
    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    let title = gtk::Label::builder().label(leg.headsign.as_ref().map(|h| f("to {a0}", &[("a0", h)])).unwrap_or(leg.to_name.clone())).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["heading"]).build();
    if leg.cancelled {
        title.add_css_class("strike");
    }
    col.append(&title);
    let sub = [leg.operator.clone().filter(|o| !o.to_lowercase().contains("lijn")), if leg.cancelled { Some(t("Cancelled").to_string()) } else { None }, if leg.live { Some(t("Live").to_string()) } else { None }].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    if !sub.is_empty() {
        col.append(&gtk::Label::builder().label(sub).xalign(0.0).css_classes(["caption", if leg.cancelled { "error-text" } else { "dim-label" }]).build());
    }
    head.append(&col);
    match leg.line.clone() {
        Some(k) => {
            let (w, d) = (win.clone(), leg.direction.clone());
            c.append(&widgets::row_button(&head, move || crate::ui::line::open(&w, k.clone(), d.clone())));
        }
        None => c.append(&head),
    }
    c.append(&widgets::divider());
    let stop_open = |key: &Option<crate::api::delijn::StopKey>, name: &str| -> Option<Rc<dyn Fn()>> {
        let (w, k, n) = (win.clone(), key.clone()?, name.to_string());
        Some(Rc::new(move || crate::ui::stop::open(&w, k.clone(), Some(n.clone()))))
    };
    c.append(&stop_line(&time::clock(leg.start), leg.scheduled_start.filter(|s| *s != leg.start).map(time::clock), &f("Get on at {a0}", &[("a0", &leg.from_name)]), leg.track.as_ref().map(|tr| f("Platform {a0}", &[("a0", tr)])), stop_open(&leg.from_stop, &leg.from_name)));
    let on_trip: Option<Rc<dyn Fn()>> = match (&leg.line, &leg.trip, &leg.direction, &leg.service_date) {
        (Some(l), Some(tr), Some(d), Some(sd)) => {
            let (w, l, tr, d, sd, fs) = (win.clone(), l.clone(), tr.clone(), d.clone(), sd.to_string(), leg.from_stop.as_ref().map(|s| s.number.clone()));
            Some(Rc::new(move || crate::ui::trip::open(&w, l.clone(), d.clone(), tr.clone(), sd.clone(), fs.clone())))
        }
        _ => None,
    };
    if leg.stops_between > 0 || on_trip.is_some() {
        let r = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        r.set_margin_start(16 + 56);
        r.set_margin_end(16);
        r.set_margin_top(6);
        r.set_margin_bottom(6);
        let l = gtk::Label::builder().label(format!("{} · {}", p("{n} stop", "{n} stops", (leg.stops_between + 1) as i64, &[]), f("{a0} min", &[("a0", &leg.minutes())]))).xalign(0.0).hexpand(true).css_classes(["caption", if on_trip.is_some() { "accent-text" } else { "dim-label" }]).build();
        r.append(&l);
        match on_trip {
            Some(cb) => {
                r.append(&gtk::Image::builder().icon_name("go-next-symbolic").pixel_size(14).tooltip_text(t("Show trip")).css_classes(["accent-text"]).build());
                c.append(&widgets::row_button(&r, move || cb()));
            }
            None => c.append(&r),
        }
    }
    c.append(&stop_line(&time::clock(leg.end), leg.scheduled_end.filter(|s| *s != leg.end).map(time::clock), &f("Get off at {a0}", &[("a0", &leg.to_name)]), None, stop_open(&leg.to_stop, &leg.to_name)));
    c
}

/// Start (or stop) trip guidance for this route.
fn guide_button(win: &Window, j: &Journey) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.append(&holder);
    b.append(&widgets::text(t("One notification tells you what's next and alerts you when to leave, when your bus or tram is about to arrive, and when to get off, using live times."), &["dim-label", "caption"]));
    let paint: Rc<dyn Fn()> = {
        let (holder, win, j) = (holder.clone(), win.clone(), j.clone());
        Rc::new(move || {
            widgets::clear(&holder);
            if alerts::guide_running() {
                holder.append(&widgets::secondary(t("Stop trip guidance"), None, |_| alerts::stop_guide()));
            } else {
                let (w, j) = (win.clone(), j.clone());
                holder.append(&widgets::cta(t("Start trip guidance"), Some("lijn-navigation-symbolic"), move |_| {
                    alerts::start_guide(&j);
                    w.toast(t("Trip guidance is on: follow along in the notification."));
                }));
            }
        })
    };
    paint();
    alerts::watch(&b, move || paint());
    b
}

/// A small, still map of the route; tap it for the full map.
fn map_preview(win: &Window, j: &Journey, index: usize) -> gtk::Widget {
    let now = time::now();
    // Taller while a ride is on its way or leaving soon, so the live bus is easy to follow.
    let soon = j.legs.iter().any(|l| !l.is_walk() && l.from_stop.is_some() && l.end > now && l.start < now + 90 * 60);
    let rm = RouteMap::new(win, j, Options { interactive: false, focus_on_bus: true, live: true, ..Default::default() });
    let o = gtk::Overlay::new();
    o.set_child(Some(&rm.widget));
    o.set_size_request(-1, if soon { 300 } else { 200 });
    o.add_css_class("map-frame");
    o.set_overflow(gtk::Overflow::Hidden);
    let w = win.clone();
    let tap = gtk::Button::builder().css_classes(["flat"]).hexpand(true).vexpand(true).opacity(0.0).build();
    tap.connect_clicked(move |_| open_route_map(&w, index));
    o.add_overlay(&tap);
    let icon = gtk::Image::builder().icon_name("lijn-open-full-symbolic").tooltip_text(t("Open the map")).css_classes(["map-fab"]).halign(gtk::Align::End).valign(gtk::Align::Start).margin_top(8).margin_end(8).can_target(false).build();
    icon.set_size_request(36, 36);
    if transit::large_text() {
        // (It covered the end of the words about the live bus.)
        icon.set_valign(gtk::Align::End);
        icon.set_margin_bottom(8);
    }
    o.add_overlay(&icon);
    o.upcast()
}

pub fn open(win: &Window, index: usize) {
    let Some(j) = crate::ui::plan::results().get(index).cloned() else { return gone(win, t("Route")) };
    let body = gtk::Box::new(gtk::Orientation::Vertical, 10);
    body.set_margin_start(20);
    body.set_margin_end(20);
    body.set_margin_bottom(32);
    body.append(&crate::ui::plan::journey_card(&j, None));
    if j.legs.iter().any(|l| !l.is_walk()) && j.end() > time::now() {
        body.append(&guide_button(win, &j));
    }
    if j.legs.iter().any(|l| l.path.len() >= 2) {
        body.append(&map_preview(win, &j, index));
    }
    for leg in &j.legs {
        if leg.is_walk() {
            body.append(&walk_leg(win, leg));
        } else {
            body.append(&ride_leg(win, leg));
        }
    }
    let src = widgets::text(if j.source == SOURCE { t("Planned by Transitous (transitous.org) from open data of every Belgian operator.") } else { t("Planned on this phone from De Lijn's timetables. Tap a ride for live times.") }, &["dim-label", "caption"]);
    src.set_margin_start(4);
    src.set_margin_top(8);
    body.append(&src);
    let (page, _) = widgets::page(t("Route"), &widgets::scroll(&body));
    win.push(&page);
    // For tests on a device: LIJNCTRL_TEST_GUIDE=1 starts trip guidance for the route that opens.
    if crate::hook!("LIJNCTRL_TEST_GUIDE").is_ok() && !alerts::guide_running() {
        alerts::start_guide(&j);
    }
}

/// The routes found on a full-screen map, one at a time; chips switch between them and the card
/// under them opens the chosen route.
pub fn open_route_map(win: &Window, index: usize) {
    let results = crate::ui::plan::results();
    if results.is_empty() {
        return gone(win, t("Route map"));
    }
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let map_holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
    map_holder.set_vexpand(true);
    root.append(&map_holder);
    let bottom = gtk::Box::new(gtk::Orientation::Vertical, 8);
    bottom.set_margin_top(8);
    bottom.set_margin_bottom(12);
    root.append(&bottom);
    let (page, _) = widgets::page(t("Route map"), &root);
    let show: Rc<std::cell::RefCell<Option<Rc<dyn Fn(usize)>>>> = Rc::new(std::cell::RefCell::new(None));
    let s: Rc<dyn Fn(usize)> = {
        let (win, map_holder, bottom, results, show) = (win.clone(), map_holder.clone(), bottom.clone(), results.clone(), show.clone());
        Rc::new(move |sel: usize| {
            let sel = if sel < results.len() { sel } else { 0 };
            let j = &results[sel];
            widgets::clear(&map_holder);
            let rm = RouteMap::new(&win, j, Options { interactive: true, focus_on_bus: true, ..Default::default() });
            rm.widget.set_vexpand(true);
            map_holder.append(&rm.widget);
            widgets::clear(&bottom);
            if results.len() > 1 {
                let items: Vec<(usize, String)> = results.iter().enumerate().map(|(i, j)| (i, format!("{} → {}", time::clock(j.start()), time::clock(j.end())))).collect();
                let show = show.clone();
                bottom.append(&widgets::chips(items, Some(sel), move |i| {
                    let f_now = show.borrow().clone();
                    if let Some(f) = f_now {
                        gtk::glib::idle_add_local_once(move || f(i));
                    }
                }));
            }
            let w = win.clone();
            let card = crate::ui::plan::journey_card(j, Some(Rc::new(move || open(&w, sel))));
            card.set_margin_start(20);
            card.set_margin_end(20);
            bottom.append(&card);
        })
    };
    show.replace(Some(s.clone()));
    {
        let show = show.clone();
        crate::ui::release::on_close(&page, move || drop(show.take()));
    }
    s(index);
    win.push(&page);
}
