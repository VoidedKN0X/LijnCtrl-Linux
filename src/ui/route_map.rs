// SPDX-License-Identifier: GPL-3.0-only
//! A route on the map (RouteMap.kt, BusMotion.kt): walks as dotted lines, rides in their line's
//! colour, the start and end, where you get on and off, and the buses and trams of the rides live
//! (with De Lijn's GTFS Realtime key), moving smoothly between their position reports.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::api::delijn::StopKey;
use crate::api::gtfs::{self, LiveFix, LiveTarget};
use crate::api::transitous::{Journey, JourneyLeg, LatLon};
use crate::data::lines::{self, LineInfo};
use crate::i18n::{f, t};
use crate::location::{self, Fix};
use crate::ui::map::{self, MapView, Marker};
use crate::ui::window::Window;
use crate::{rt, time};

/// An extra stop to show (the trip and line maps show every stop).
#[derive(Clone)]
pub struct MapStop {
    pub point: LatLon,
    pub name: String,
    pub stop: Option<StopKey>,
}

// ---------------------------------------------------------------- smooth movement (BusMotion.kt)

/// A route line in metres around its first point, for measuring and walking along it.
struct PathGeometry {
    lat0: f64,
    lon0: f64,
    kx: f64,
    ky: f64,
    xs: Vec<f64>,
    ys: Vec<f64>,
    cum: Vec<f64>,
}

impl PathGeometry {
    fn new(points: &[LatLon]) -> Self {
        let lat0 = points[0].lat;
        let lon0 = points[0].lon;
        let kx = 111_320.0 * lat0.to_radians().cos();
        let ky = 110_540.0;
        let xs: Vec<f64> = points.iter().map(|p| (p.lon - lon0) * kx).collect();
        let ys: Vec<f64> = points.iter().map(|p| (p.lat - lat0) * ky).collect();
        let mut cum = vec![0.0; points.len()];
        for i in 1..points.len() {
            cum[i] = cum[i - 1] + (xs[i] - xs[i - 1]).hypot(ys[i] - ys[i - 1]);
        }
        Self { lat0, lon0, kx, ky, xs, ys, cum }
    }
    fn length(&self) -> f64 {
        *self.cum.last().unwrap_or(&0.0)
    }
    /// How far along the line the closest point is, and how far the point is from the line (metres).
    fn project(&self, lat: f64, lon: f64) -> (f64, f64) {
        let px = (lon - self.lon0) * self.kx;
        let py = (lat - self.lat0) * self.ky;
        let (mut best_s, mut best_d) = (0.0, f64::MAX);
        for i in 0..self.xs.len().saturating_sub(1) {
            let dx = self.xs[i + 1] - self.xs[i];
            let dy = self.ys[i + 1] - self.ys[i];
            let len2 = dx * dx + dy * dy;
            let t = if len2 == 0.0 { 0.0 } else { (((px - self.xs[i]) * dx + (py - self.ys[i]) * dy) / len2).clamp(0.0, 1.0) };
            let (qx, qy) = (self.xs[i] + t * dx, self.ys[i] + t * dy);
            let d = (px - qx).hypot(py - qy);
            if d < best_d {
                best_d = d;
                best_s = self.cum[i] + t * len2.sqrt();
            }
        }
        (best_s, best_d)
    }
    /// The point `s` metres along the line, and the heading there (degrees from north).
    fn point_at(&self, s: f64) -> (f64, f64, f32) {
        let d = s.clamp(0.0, self.length());
        let mut i = self.cum.iter().position(|c| *c >= d).unwrap_or(self.cum.len() - 1).max(1);
        if i >= self.cum.len() {
            i = self.cum.len() - 1;
        }
        let seg = self.cum[i] - self.cum[i - 1];
        let t = if seg == 0.0 { 0.0 } else { (d - self.cum[i - 1]) / seg };
        let x = self.xs[i - 1] + (self.xs[i] - self.xs[i - 1]) * t;
        let y = self.ys[i - 1] + (self.ys[i] - self.ys[i - 1]) * t;
        let heading = (self.xs[i] - self.xs[i - 1]).atan2(self.ys[i] - self.ys[i - 1]).to_degrees();
        (self.lat0 + y / self.ky, self.lon0 + x / self.kx, ((heading + 360.0) % 360.0) as f32)
    }
}

/// Smooth movement for one vehicle between its reports: it moves on along its route at the measured
/// speed for a short while, and glides to each new report instead of jumping.
struct BusTrack {
    path: Option<PathGeometry>,
    last_report_ms: Option<i64>,
    s0: f64,
    t0: i64,
    speed: f64,
    on_path: bool,
    offset_s: f64,
    offset_since: i64,
    from: (f64, f64),
    to: (f64, f64),
    glide_since: i64,
    bearing: Option<f32>,
    vehicle_id: Option<String>,
    reported_at: Option<i64>,
}

impl BusTrack {
    fn new(path: Option<PathGeometry>) -> Self {
        Self { path, last_report_ms: None, s0: 0.0, t0: 0, speed: 0.0, on_path: false, offset_s: 0.0, offset_since: 0, from: (0.0, 0.0), to: (0.0, 0.0), glide_since: 0, bearing: None, vehicle_id: None, reported_at: None }
    }
    fn has_fix(&self) -> bool {
        self.last_report_ms.is_some()
    }
    fn extrapolation(&self, now: i64) -> f64 {
        ((now - self.t0) as f64 / 1000.0).clamp(0.0, 15.0)
    }
    fn along(&self, now: i64) -> f64 {
        let decay = (-((now - self.offset_since) as f64) / 450.0).exp();
        self.s0 + self.speed * self.extrapolation(now) + self.offset_s * decay
    }
    fn update(&mut self, fix: &LiveFix, now: i64) {
        let report = fix.reported_at.map(|s| s * 1000).unwrap_or(now).min(now);
        if fix.vehicle_id.is_some() {
            self.vehicle_id = fix.vehicle_id.clone();
        }
        if self.last_report_ms.is_some_and(|l| report <= l) {
            return;
        }
        let previous = self.last_report_ms;
        self.reported_at = fix.reported_at;
        self.bearing = fix.bearing.or(self.bearing);
        let cur = if previous.is_some() { let p = self.position(now); (p.0, p.1) } else { (fix.lat, fix.lon) };
        let proj = self.path.as_ref().map(|p| p.project(fix.lat, fix.lon));
        let now_on_path = proj.is_some_and(|p| p.1 <= 120.0);
        let shown = if self.on_path && previous.is_some() { Some(self.along(now)) } else { None };
        if now_on_path {
            let s = proj.unwrap().0;
            if self.on_path {
                if let Some(prev) = previous {
                    let dt = (report - prev) as f64 / 1000.0;
                    if (1.0..=90.0).contains(&dt) {
                        let measured = ((s - self.s0) / dt).clamp(0.0, 25.0);
                        self.speed = if self.speed == 0.0 { measured } else { 0.5 * self.speed + 0.5 * measured };
                    } else if dt > 90.0 {
                        self.speed = 0.0;
                    }
                }
            } else {
                self.speed = 0.0;
            }
            self.s0 = s;
            self.t0 = report;
            let predicted = self.s0 + self.speed * self.extrapolation(now);
            self.offset_s = shown.map(|x| x - predicted).filter(|d| d.abs() < 600.0).unwrap_or(0.0);
            self.offset_since = now;
        }
        self.on_path = now_on_path;
        self.from = cur;
        self.to = (fix.lat, fix.lon);
        self.glide_since = now;
        self.last_report_ms = Some(report);
    }
    fn position(&self, now: i64) -> (f64, f64, Option<f32>) {
        if self.on_path {
            if let Some(p) = &self.path {
                let (a, b, h) = p.point_at(self.along(now));
                return (a, b, Some(h));
            }
        }
        let t = ((now - self.glide_since) as f64 / 900.0).clamp(0.0, 1.0);
        let e = t * t * (3.0 - 2.0 * t);
        (self.from.0 + (self.to.0 - self.from.0) * e, self.from.1 + (self.to.1 - self.from.1) * e, self.bearing)
    }
}

// ---------------------------------------------------------------- colours and icons

fn rgba(hex: &str) -> gtk::gdk::RGBA {
    gtk::gdk::RGBA::parse(format!("#{}", hex.trim_start_matches('#'))).unwrap_or(gtk::gdk::RGBA::BLACK)
}

fn lum(c: &gtk::gdk::RGBA) -> f64 {
    0.2126 * c.red() as f64 + 0.7152 * c.green() as f64 + 0.0722 * c.blue() as f64
}

fn accent() -> gtk::gdk::RGBA {
    crate::theme::palette().accent_text_rgba()
}

/// The badge for a ride: De Lijn's colours when the line is known, otherwise the planner's.
pub fn leg_badge_info(leg: &JourneyLeg) -> Option<LineInfo> {
    if let Some(i) = leg.line.as_ref().and_then(lines::get) {
        return Some(i);
    }
    leg.badge.as_ref().map(|b| LineInfo::plain(b, leg.badge_foreground.clone(), leg.badge_background.clone()))
}

/// The colour a ride is drawn in: the line's own, unless it's too pale to see on the map.
fn ride_color(info: Option<&LineInfo>) -> gtk::gdk::RGBA {
    let valid = |s: &Option<String>| s.as_ref().filter(|x| x.len() == 6).map(|x| rgba(x));
    if let Some(bg) = info.and_then(|i| valid(&i.background)) {
        if lum(&bg) < 0.85 {
            return bg;
        }
    }
    if let Some(o) = info.and_then(|i| valid(&i.background_border).or_else(|| valid(&i.foreground))) {
        if lum(&o) < 0.85 {
            return o;
        }
    }
    accent()
}

/// A bus or tram: a circle in the line's colour with its number, and a pointer showing its heading.
struct BusIcon {
    area: gtk::DrawingArea,
    state: Rc<RefCell<(String, gtk::gdk::RGBA, Option<f32>)>>,
}

impl BusIcon {
    fn new(label: String, fill: gtk::gdk::RGBA) -> Self {
        let area = gtk::DrawingArea::builder().content_width(52).content_height(52).can_target(false).build();
        let state = Rc::new(RefCell::new((label, fill, None)));
        let s = state.clone();
        area.set_draw_func(move |_, cr, w, h| {
            let (label, fill, bearing) = s.borrow().clone();
            let (c, r) = (w.min(h) as f64 / 2.0, 16.0);
            let (fr, fg, fb) = (fill.red() as f64, fill.green() as f64, fill.blue() as f64);
            if let Some(b) = bearing {
                cr.save().ok();
                cr.translate(c, c);
                cr.rotate((b as f64).to_radians());
                cr.move_to(0.0, -r - 9.0);
                cr.line_to(-7.0, -r + 3.0);
                cr.line_to(7.0, -r + 3.0);
                cr.close_path();
                cr.set_source_rgb(1.0, 1.0, 1.0);
                cr.set_line_width(3.0);
                cr.set_line_join(gtk::cairo::LineJoin::Round);
                let _ = cr.stroke_preserve();
                cr.set_source_rgb(fr, fg, fb);
                let _ = cr.fill();
                cr.restore().ok();
            }
            cr.arc(c, c, r, 0.0, std::f64::consts::TAU);
            cr.set_source_rgb(fr, fg, fb);
            let _ = cr.fill_preserve();
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(3.0);
            let _ = cr.stroke();
            let text = label.chars().take(4).collect::<String>();
            let size = match text.chars().count() {
                0..=2 => 14.0,
                3 => 12.0,
                _ => 10.0,
            };
            cr.select_font_face("Sans", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Bold);
            cr.set_font_size(size);
            if lum(&fill) > 0.5 { cr.set_source_rgb(0.0, 0.0, 0.0) } else { cr.set_source_rgb(1.0, 1.0, 1.0) }
            if let Ok(ext) = cr.text_extents(&text) {
                cr.move_to(c - ext.width() / 2.0 - ext.x_bearing(), c - ext.height() / 2.0 - ext.y_bearing());
                let _ = cr.show_text(&text);
            }
        });
        Self { area, state }
    }
    fn set_bearing(&self, b: Option<f32>) {
        self.state.borrow_mut().2 = b;
        self.area.queue_draw();
    }
}

// ---------------------------------------------------------------- the map

enum LiveState {
    Searching,
    Found(Option<i64>, Option<i32>),
    NotFound,
    Failed(String),
}

pub struct RouteMap {
    pub widget: gtk::Overlay,
}

pub struct Options {
    pub interactive: bool,
    pub extra_stops: Vec<MapStop>,
    /// What to look for on the road for each ride; by default worked out from the rides' stops and times.
    pub live_targets: Option<Vec<Option<LiveTarget>>>,
    /// Zoom to the vehicle the first time it's found.
    pub focus_on_bus: bool,
    /// More vehicles, drawn like the first ride (the line map shows every vehicle on the line).
    pub extra_vehicles: Rc<RefCell<Vec<LiveTarget>>>,
    pub live: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { interactive: true, extra_stops: vec![], live_targets: None, focus_on_bus: false, extra_vehicles: Rc::new(RefCell::new(vec![])), live: true }
    }
}

struct Live {
    tracks: HashMap<usize, BusTrack>,
    icons: HashMap<usize, (Marker, BusIcon, i32)>,
    occupancy: HashMap<usize, Option<i32>>,
    last_full: i64,
    focused: bool,
    targets: Vec<Option<LiveTarget>>,
}

impl RouteMap {
    pub fn new(win: &Window, journey: &Journey, opts: Options) -> Rc<Self> {
        let map = MapView::new(opts.interactive);
        map.set_view(map::FLANDERS.0, map::FLANDERS.1, 9.0);
        let widget = map.overlay.clone();
        let rides: Vec<JourneyLeg> = journey.legs.iter().filter(|l| !l.is_walk()).cloned().collect();
        let mut all: Vec<(f64, f64)> = vec![];
        let dark = adw::StyleManager::default().is_dark();
        // Lines: walks dotted, rides in their colour with a thin edge so light lines stay visible.
        for leg in &journey.legs {
            let pts: Vec<(f64, f64)> = leg.path.iter().filter(|p| p.lat != 0.0 && p.lon != 0.0).map(|p| (p.lat, p.lon)).collect();
            if pts.len() < 2 {
                continue;
            }
            all.extend(pts.iter().copied());
            if leg.is_walk() {
                map.add_path(&pts, &rgba(if dark { "BDBDBD" } else { "616161" }), 4.0, true);
            } else {
                map.add_path(&pts, &rgba(if dark { "121212" } else { "FFFFFF" }), 9.0, false);
                map.add_path(&pts, &ride_color(leg_badge_info(leg).as_ref()), 6.0, false);
            }
        }
        let open_stop = |key: &Option<StopKey>, name: &str| -> Option<Rc<dyn Fn()>> {
            if !opts.interactive {
                return None;
            }
            let (w, k, n) = (win.clone(), key.clone()?, name.to_string());
            Some(Rc::new(move || crate::ui::stop::open(&w, k.clone(), Some(n.clone()))))
        };
        for s in &opts.extra_stops {
            if s.point.lat == 0.0 {
                continue;
            }
            all.push((s.point.lat, s.point.lon));
            map.marker(s.point.lat, s.point.lon, &map::dot("stop-dot", Some(&s.name), open_stop(&s.stop, &s.name)), false);
        }
        for leg in journey.legs.iter().filter(|l| !l.is_walk() && l.path.len() >= 2) {
            for (p, name, key) in [(leg.path[0], &leg.from_name, &leg.from_stop), (*leg.path.last().unwrap(), &leg.to_name, &leg.to_stop)] {
                map.marker(p.lat, p.lon, &map::dot("ride-end", Some(name), open_stop(key, name)), false);
            }
        }
        if let Some(first) = journey.legs.iter().find(|l| !l.path.is_empty()).map(|l| l.path[0]) {
            map.marker(first.lat, first.lon, &map::dot("route-start", journey.legs.first().map(|l| l.from_name.as_str()), None), false);
        }
        if let Some(last) = journey.legs.iter().rev().find(|l| !l.path.is_empty()).and_then(|l| l.path.last().copied()) {
            map.marker(last.lat, last.lon, &map::dot("route-end", journey.legs.last().map(|l| l.to_name.as_str()), None), false);
        }
        if all.len() == 1 {
            map.set_view(all[0].0, all[0].1, 16.0);
        } else {
            map.fit(all, 36.0, 17.0);
        }
        widget.add_overlay(&map::credit());

        let me = Rc::new(Self { widget: widget.clone() });

        // Test builds say when the page is really gone, not only closed.
        #[cfg(feature = "testhooks")]
        map.overlay.add_weak_ref_notify_local(|| eprintln!("TEST map: freed"));
        // Your position, and following it (interactive maps).
        if opts.interactive {
            let following = Rc::new(Cell::new(false));
            let watch: Rc<RefCell<Option<location::Watch>>> = Rc::new(RefCell::new(None));
            let me_marker: Rc<RefCell<Option<Marker>>> = Rc::new(RefCell::new(None));
            let fab = gtk::Button::builder().icon_name("find-location-symbolic").tooltip_text(t("Follow my location")).css_classes(["map-fab"]).halign(gtk::Align::End).valign(gtk::Align::End).margin_end(12).margin_bottom(12).build();
            // The position is followed only while the map is in front of you: not behind the app lock, another
            // app or another page. `wanted`: it was on, and goes on again when the map is back.
            let wanted = Rc::new(Cell::new(false));
            let front = Rc::new(Cell::new(false));
            let run: Rc<dyn Fn()> = {
                let (map2, following2, watch2, mm, b, wanted, front) = (map.weakly(), following.clone(), watch.clone(), me_marker.clone(), fab.downgrade(), wanted.clone(), front.clone());
                let starting = Rc::new(Cell::new(false));
                Rc::new(move || {
                    if !(wanted.get() && front.get()) {
                        watch2.replace(None);
                        return;
                    }
                    if watch2.borrow().is_some() || starting.get() {
                        return;
                    }
                    // (Weakly: the map's own watcher holds this.)
                    let Some(map2) = map2() else { return };
                    starting.set(true);
                    let (map3, following3, watch3, mm2, b2) = (map2.clone(), following2.clone(), watch2.clone(), mm.clone(), b.clone());
                    let (wanted, front, starting) = (wanted.clone(), front.clone(), starting.clone());
                    rt::spawn_local(async move {
                        let (map4, f4, mm3, want2) = (map3.clone(), following3.clone(), mm2.clone(), wanted.clone());
                        let w = location::watch(true, move |fx| match fx {
                            Fix::At(a, c) => {
                                let existing = mm3.borrow().is_some();
                                if existing {
                                    if let Some(m) = mm3.borrow().as_ref() {
                                        MapView::move_marker(m, a, c);
                                    }
                                } else {
                                    mm3.replace(Some(map4.marker(a, c, &map::dot("me-dot", None, None), true)));
                                }
                                if f4.get() {
                                    let z = map4.zoom().max(17.0);
                                    map4.go_to(a, c, z);
                                }
                            }
                            _ => {
                                f4.set(false);
                                want2.set(false);
                                if let Some(b) = b2.upgrade() {
                                    b.remove_css_class("on");
                                }
                            }
                        })
                        .await;
                        starting.set(false);
                        // (Left before the location service had answered: off again.)
                        if wanted.get() && front.get() {
                            watch3.replace(w);
                        }
                    });
                })
            };
            {
                let (following, wanted, run) = (following.clone(), wanted.clone(), run.clone());
                fab.connect_clicked(move |b| {
                    let on = !following.get();
                    following.set(on);
                    wanted.set(on);
                    if on {
                        b.add_css_class("on");
                    } else {
                        b.remove_css_class("on");
                    }
                    run();
                });
            }
            {
                let (front, run) = (front.clone(), run.clone());
                crate::ui::in_front::watch(&map.overlay, move |on| {
                    front.set(on);
                    run();
                });
            }
            widget.add_overlay(&fab);
            // Moving the map yourself stops following.
            let drag = gtk::GestureDrag::new();
            let (following4, fab2) = (following.clone(), fab.clone());
            drag.connect_drag_update(move |_, dx, dy| {
                if following4.get() && (dx.abs() > 12.0 || dy.abs() > 12.0) {
                    following4.set(false);
                    fab2.remove_css_class("on");
                }
            });
            drag.set_propagation_phase(gtk::PropagationPhase::Capture);
            map.overlay.add_controller(drag);
            // The location client stops with the map.
            widget.connect_destroy(move |_| {
                wanted.set(false);
                watch.replace(None);
            });
        }

        // ---------------- live vehicles (needs the GTFS Realtime key)
        if !opts.live {
            return me;
        }
        let chip_label = gtk::Label::builder().wrap(true).lines(2).build();
        let chip_icon = gtk::Image::from_icon_name("lijn-bus-symbolic");
        let chip_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        chip_box.append(&chip_icon);
        chip_box.append(&chip_label);
        let chip = gtk::Button::builder().child(&chip_box).css_classes(["map-chip", "flat"]).halign(gtk::Align::Center).valign(gtk::Align::Start).margin_top(8).margin_start(16).margin_end(16).build();
        chip.set_can_target(gtfs::has_key() == false);
        {
            let w = win.clone();
            chip.connect_clicked(move |_| crate::ui::setup::open_gtfs_key(&w));
        }
        let now0 = time::now();
        let due_soon = |l: &JourneyLeg| l.end >= now0 - 120 && l.start <= now0 + 90 * 60;
        let quick: Vec<Option<LiveTarget>> = rides
            .iter()
            .enumerate()
            .map(|(i, leg)| {
                if let Some(t) = opts.live_targets.as_ref().and_then(|v| v.get(i).cloned()) {
                    return t;
                }
                if opts.live_targets.is_some() || !due_soon(leg) {
                    return None;
                }
                let mut stops = HashMap::new();
                if let Some(s) = &leg.from_stop {
                    stops.insert(s.number.clone(), leg.start);
                }
                if let Some(s) = &leg.to_stop {
                    stops.insert(s.number.clone(), leg.end);
                }
                if stops.is_empty() { None } else { Some(LiveTarget { stops, trip_number: leg.trip.clone() }) }
            })
            .collect();
        let wants_live = quick.iter().any(|t| t.is_some()) || !opts.extra_vehicles.borrow().is_empty() || opts.live_targets.is_none() && rides.iter().any(|l| due_soon(l) && l.from_stop.is_some());
        if !wants_live {
            return me;
        }
        widget.add_overlay(&chip);
        let state = Rc::new(RefCell::new(LiveState::Searching));
        let live = Rc::new(RefCell::new(Live { tracks: HashMap::new(), icons: HashMap::new(), occupancy: HashMap::new(), last_full: 0, focused: false, targets: quick.clone() }));
        let render_chip: Rc<dyn Fn()> = {
            let (state, chip_label, chip_icon) = (state.clone(), chip_label.clone(), chip_icon.clone());
            Rc::new(move || {
                let text = if !gtfs::has_key() {
                    t("Add a GTFS Realtime key in Settings to see buses live").to_string()
                } else {
                    match &*state.borrow() {
                        LiveState::Searching => t("Looking for the bus on the road…").into(),
                        LiveState::NotFound => t("No live position for this bus right now · tap for details").into(),
                        LiveState::Failed(m) => m.clone(),
                        LiveState::Found(newest, occ) => {
                            let base = match newest {
                                None => t("Live position").to_string(),
                                Some(n) => {
                                    let ago = (time::now() - n).max(0);
                                    if ago < 60 { f("Live position · {a0} s ago", &[("a0", &ago)]) } else { f("Live position · {a0} min ago", &[("a0", &(ago / 60))]) }
                                }
                            };
                            match gtfs::occupancy_label(*occ) {
                                Some(o) => format!("{base} · {o}"),
                                None => base,
                            }
                        }
                    }
                };
                chip_label.set_label(&text);
                if matches!(&*state.borrow(), LiveState::Found(..)) {
                    chip_icon.add_css_class("accent-text");
                } else {
                    chip_icon.remove_css_class("accent-text");
                }
            })
        };
        render_chip();
        if !gtfs::has_key() {
            return me;
        }
        // The full target per ride: every stop of the ride's trip, so a bus still far away is found too.
        if opts.live_targets.is_none() {
            let (live, rides2, extra) = (live.clone(), rides.clone(), opts.extra_vehicles.clone());
            rt::spawn_local(async move {
                let mut full = vec![];
                for (i, leg) in rides2.iter().enumerate() {
                    let q = live.borrow().targets.get(i).cloned().flatten();
                    if leg.from_stop.is_none() || !(leg.end >= now0 - 120 && leg.start <= now0 + 90 * 60) {
                        full.push(q);
                        continue;
                    }
                    let l = leg.clone();
                    let t = rt::run(async move { crate::repo::ride_target(&l).await }).await;
                    full.push(t.or(q));
                }
                let _ = extra;
                live.borrow_mut().targets = full;
            });
        }
        let ride_leg = {
            let rides = rides.clone();
            move |i: usize| -> Option<JourneyLeg> { rides.get(i).cloned().or_else(|| rides.first().cloned()) }
        };
        let ride_leg = Rc::new(ride_leg);
        // Finding the vehicles: the whole feed now and then; in between, each found vehicle on its own.
        {
            let (live, state, render_chip, map, extra, ride_leg, widget_weak) = (live.clone(), state.clone(), render_chip.clone(), map.clone(), opts.extra_vehicles.clone(), ride_leg.clone(), widget.downgrade());
            let focus = opts.focus_on_bus;
            rt::spawn_local(async move {
                loop {
                    let Some(w) = widget_weak.upgrade() else { break };
                    if !w.is_mapped() {
                        drop(w);
                        glib::timeout_future(std::time::Duration::from_millis(1500)).await;
                        continue;
                    }
                    drop(w);
                    let now = time::now_ms();
                    let (followed, wanted, since_full) = {
                        let l = live.borrow();
                        let followed: Vec<(usize, String)> = l.tracks.iter().filter_map(|(i, t)| t.vehicle_id.clone().map(|v| (*i, v))).collect();
                        let mut wanted: Vec<(usize, LiveTarget)> = l.targets.iter().enumerate().filter_map(|(i, t)| t.clone().map(|t| (i, t))).collect();
                        let base = l.targets.len();
                        wanted.extend(extra.borrow().iter().cloned().enumerate().map(|(j, t)| (base + j, t)));
                        (followed, wanted, now - l.last_full)
                    };
                    let fast = gtfs::can_follow_fast() && !followed.is_empty() && since_full < gtfs::RELOCATE_MS && (followed.len() == wanted.len() || since_full < gtfs::REFRESH_MS);
                    let result: anyhow::Result<Vec<(usize, LiveFix)>> = if fast {
                        rt::run(async move {
                            let mut out = vec![];
                            for (i, v) in followed {
                                if let Some(fx) = gtfs::follow(v).await? {
                                    out.push((i, fx));
                                }
                            }
                            Ok(out)
                        })
                        .await
                    } else {
                        let idx: Vec<usize> = wanted.iter().map(|(i, _)| *i).collect();
                        let targets: Vec<LiveTarget> = wanted.into_iter().map(|(_, t)| t).collect();
                        let r = rt::run(gtfs::locate(targets)).await;
                        live.borrow_mut().last_full = time::now_ms();
                        r.map(|fixes| fixes.into_iter().zip(idx).filter_map(|(f, i)| f.map(|f| (i, f))).collect())
                    };
                    match result {
                        Err(e) => {
                            if live.borrow().tracks.is_empty() {
                                state.replace(LiveState::Failed(crate::api::humanize(&e)));
                            }
                        }
                        Ok(fixes) => {
                            let now = time::now_ms();
                            {
                                let mut l = live.borrow_mut();
                                for (i, fx) in fixes {
                                    l.occupancy.insert(i, fx.occupancy);
                                    let leg = ride_leg(i);
                                    let track = l.tracks.entry(i).or_insert_with(|| {
                                        let pts: Vec<LatLon> = leg.as_ref().map(|g| g.path.iter().filter(|p| p.lat != 0.0).copied().collect()).unwrap_or_default();
                                        BusTrack::new(if pts.len() >= 2 { Some(PathGeometry::new(&pts)) } else { None })
                                    });
                                    track.update(&fx, now);
                                }
                            }
                            let l = live.borrow();
                            let seen: Vec<(&usize, &BusTrack)> = l.tracks.iter().filter(|(_, t)| t.has_fix()).collect();
                            let occ = if seen.len() == 1 { l.occupancy.get(seen[0].0).copied().flatten() } else { None };
                            state.replace(if seen.is_empty() { LiveState::NotFound } else { LiveState::Found(seen.iter().filter_map(|(_, t)| t.reported_at).max(), occ) });
                            if focus && !l.focused && !seen.is_empty() {
                                let (ride, track) = seen.iter().min_by_key(|(i, _)| **i).unwrap();
                                let (lat, lon, _) = track.position(now);
                                let leg = ride_leg(**ride);
                                let boarding = leg.as_ref().and_then(|g| g.path.first().copied()).filter(|_| leg.as_ref().is_some_and(|g| time::now() < g.start));
                                drop(l);
                                live.borrow_mut().focused = true;
                                match boarding {
                                    Some(b) => map.fit(vec![(lat, lon), (b.lat, b.lon)], 56.0, 16.5),
                                    None => map.go_to(lat, lon, map.zoom().max(15.0)),
                                }
                            }
                        }
                    }
                    render_chip();
                    let delay = {
                        let l = live.borrow();
                        let followed: Vec<Option<i64>> = l.tracks.values().filter(|t| t.vehicle_id.is_some()).map(|t| t.reported_at).collect();
                        if !followed.is_empty() && gtfs::can_follow_fast() {
                            let all_found = followed.len() >= l.targets.iter().filter(|t| t.is_some()).count() + extra.borrow().len();
                            gtfs::follow_delay_ms(&followed, time::now_ms(), if all_found { gtfs::REPORT_MS } else { gtfs::REFRESH_MS })
                        } else {
                            gtfs::REFRESH_MS
                        }
                    };
                    glib::timeout_future(std::time::Duration::from_millis(delay as u64)).await;
                }
            });
        }
        // Drawing the vehicles: about 12 times a second, so they move smoothly between reports.
        {
            let (live, map, ride_leg, widget_weak) = (live.clone(), map.clone(), ride_leg.clone(), widget.downgrade());
            glib::timeout_add_local(std::time::Duration::from_millis(80), move || {
                let Some(w) = widget_weak.upgrade() else { return glib::ControlFlow::Break };
                if !w.is_mapped() {
                    return glib::ControlFlow::Continue;
                }
                let now = time::now_ms();
                let mut l = live.borrow_mut();
                let positions: Vec<(usize, f64, f64, Option<f32>)> = l.tracks.iter().filter(|(_, t)| t.has_fix()).map(|(i, t)| {
                    let (a, b, h) = t.position(now);
                    (*i, a, b, h)
                }).collect();
                for (i, lat, lon, heading) in positions {
                    let bucket = heading.map(|h| (h / 15.0).round() as i32).unwrap_or(-1);
                    if let Some((m, icon, b)) = l.icons.get_mut(&i) {
                        MapView::move_marker(m, lat, lon);
                        if *b != bucket {
                            *b = bucket;
                            icon.set_bearing(heading);
                        }
                    } else {
                        let leg = ride_leg(i);
                        let info = leg.as_ref().and_then(leg_badge_info);
                        let label = info.as_ref().map(|x| x.public_number.clone()).or_else(|| leg.as_ref().and_then(|g| g.badge.clone())).unwrap_or_default();
                        let icon = BusIcon::new(label, ride_color(info.as_ref()));
                        icon.set_bearing(heading);
                        let m = map.marker(lat, lon, &icon.area, true);
                        l.icons.insert(i, (m, icon, bucket));
                    }
                }
                glib::ControlFlow::Continue
            });
        }
        me
    }
}
