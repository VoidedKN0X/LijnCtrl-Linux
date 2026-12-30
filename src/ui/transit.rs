// SPDX-License-Identifier: GPL-3.0-only
//! Departures, line badges and disruptions on screen (Transit.kt, LiveAlerts.kt): the pieces every
//! departure board, stop, trip and line page is made of.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::api::delijn::LineKey;
use crate::api::departures::{Departure, Disruption};
use crate::api::gtfs::{pick_text, RtAlert};
use crate::data::lines::{self, LineInfo};
use crate::i18n::{f, t};
use crate::time;
use crate::ui::widgets;

// ---------------------------------------------------------------- line badges

thread_local! {
    static BADGE_CSS: RefCell<(Option<gtk::CssProvider>, HashSet<String>, String)> = RefCell::new((None, HashSet::new(), String::new()));
    /// The messages that are unfolded. The boards are drawn again every 10 s, which folded them up
    /// again while you were reading.
    static UNFOLDED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

fn is_unfolded(key: &str) -> bool {
    UNFOLDED.with(|u| u.borrow().contains(key))
}

fn set_unfolded(key: &str, open: bool) {
    UNFOLDED.with(|u| {
        if open {
            u.borrow_mut().insert(key.to_string());
        } else {
            u.borrow_mut().remove(key);
        }
    });
}

fn hex(v: Option<&str>) -> Option<(f64, f64, f64, String)> {
    let s = v?.trim().trim_start_matches('#');
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(s, 16).ok()?;
    Some((((n >> 16) & 255) as f64 / 255.0, ((n >> 8) & 255) as f64 / 255.0, (n & 255) as f64 / 255.0, s.to_uppercase()))
}

fn luminance(r: f64, g: f64, b: f64) -> f64 {
    let c = |x: f64| if x <= 0.03928 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) };
    0.2126 * c(r) + 0.7152 * c(g) + 0.0722 * c(b)
}

/// A style class painting a badge in De Lijn's colours (made once per colour combination).
fn badge_class(info: &LineInfo) -> Option<String> {
    let (r, g, b, bg) = hex(info.background.as_deref())?;
    let fg = hex(info.foreground.as_deref()).map(|x| x.3).unwrap_or_else(|| if luminance(r, g, b) > 0.5 { "000000".into() } else { "FFFFFF".into() });
    let border = hex(info.background_border.as_deref()).map(|x| x.3).filter(|x| *x != bg);
    let class = format!("lb-{bg}-{fg}-{}", border.as_deref().unwrap_or("x"));
    BADGE_CSS.with(|c| {
        let mut c = c.borrow_mut();
        if c.1.insert(class.clone()) {
            let border_css = border.map(|b| format!("box-shadow: inset 0 0 0 2px #{b};")).unwrap_or_default();
            c.2.push_str(&format!(".{class} {{ background: #{bg}; color: #{fg}; {border_css} }}\n"));
            if c.0.is_none() {
                let p = gtk::CssProvider::new();
                if let Some(d) = gtk::gdk::Display::default() {
                    gtk::style_context_add_provider_for_display(&d, &p, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
                }
                c.0 = Some(p);
            }
            let css = c.2.clone();
            if let Some(p) = &c.0 {
                p.load_from_string(&css);
            }
        }
    });
    Some(class)
}

/// The line's number in De Lijn's own colours (as on the bus and the stop sign).
pub fn line_badge(info: Option<&LineInfo>, fallback: &str, large: bool, min_width: i32) -> gtk::Label {
    let text = info.map(|i| i.public_number.clone()).unwrap_or_else(|| fallback.to_string());
    let l = gtk::Label::builder().label(&text).css_classes(["line-badge"]).valign(gtk::Align::Center).halign(gtk::Align::Start).build();
    l.set_size_request(min_width, -1);
    if large {
        l.add_css_class("large");
    }
    if let Some(c) = info.and_then(badge_class) {
        l.add_css_class(&c);
    }
    l.set_tooltip_text(Some(&text));
    l
}

/// The badge of a departure's line (from the line cache).
pub fn departure_badge(d: &Departure, min_width: i32) -> gtk::Label {
    let info = d.line_key().and_then(|k| lines::get(&k));
    line_badge(info.as_ref(), d.line.as_deref().unwrap_or(""), false, min_width)
}

pub fn key_badge(k: &LineKey, large: bool, min_width: i32) -> gtk::Label {
    line_badge(lines::get(k).as_ref(), &k.line, large, min_width)
}

/// "Bus" or "Tram".
pub fn kind_name(info: Option<&LineInfo>) -> &'static str {
    if info.is_some_and(|i| i.is_tram()) { t("Tram") } else { t("Bus") }
}

// ---------------------------------------------------------------- times

/// How a departure time is written: "Now", "4 min" or "14:32".
pub fn departure_label(d: &Departure, now: i64, clock: bool) -> String {
    let minutes = (d.time() - now).div_euclid(60);
    if clock {
        time::clock(d.time())
    } else if minutes <= 0 {
        t("Now").into()
    } else if minutes < 60 {
        f("{a0} min", &[("a0", &minutes)])
    } else {
        time::clock(d.time())
    }
}

fn delay_text(delay: i64) -> String {
    if delay >= 1 {
        f("+{a0} min late", &[("a0", &delay)])
    } else {
        f("{a0} min early", &[("a0", &-delay)])
    }
}

pub fn large_text() -> bool {
    gtk::Settings::default().is_some_and(|s| s.gtk_xft_dpi() > 120_000)
}

/// The time on the right: "4 min" in mono (accent when live, with a square dot), how late it is, or Cancelled.
pub fn departure_time(d: &Departure, now: i64, clock: bool, compact: bool) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 1);
    b.set_valign(gtk::Align::Center);
    if d.cancelled {
        b.append(&gtk::Label::builder().label(t("Cancelled").to_uppercase()).css_classes(["cancel-label"]).xalign(1.0).build());
        b.append(&gtk::Label::builder().label(time::clock(d.scheduled)).css_classes(["mono", "dim-label", "strike"]).xalign(1.0).build());
        return b;
    }
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.set_halign(gtk::Align::End);
    if d.live {
        let dot = gtk::Box::builder().css_classes(["status-dot"]).valign(gtk::Align::Center).tooltip_text(t("Live")).build();
        row.append(&dot);
    }
    let main = gtk::Label::builder().label(departure_label(d, now, clock)).css_classes(["departure-time"]).xalign(1.0).build();
    if compact {
        main.add_css_class("compact");
    }
    if d.live {
        main.add_css_class("live");
    }
    row.append(&main);
    b.append(&row);
    let delay = d.delay_minutes();
    let sub = match delay {
        None => t("Timetable").to_string(),
        Some(x) if x >= 1 || x <= -1 => delay_text(x),
        // Easter egg: live times that are spot on get a little wow.
        Some(_) => format!("{} · {}", t("On time"), t("wow ✨")),
    };
    let text = if !clock && delay.is_some_and(|x| x != 0) { format!("{sub} · {}", time::clock(d.time())) } else { sub };
    // Large text: "+4 min late" above "18:10". On one line they left no room for where the bus goes.
    let text = if large_text() { text.replace(" · ", "\n") } else { text };
    let s = gtk::Label::builder().label(text.to_uppercase()).css_classes(["departure-sub"]).xalign(1.0).justify(gtk::Justification::Right).build();
    if large_text() {
        s.set_wrap(true);
        s.set_natural_wrap_mode(gtk::NaturalWrapMode::None);
    }
    match delay {
        None => s.add_css_class("timetable"),
        Some(x) if x >= 3 => s.add_css_class("late"),
        _ => {}
    }
    b.append(&s);
    b
}

// ---------------------------------------------------------------- disruptions

fn period(item: &Disruption) -> Option<String> {
    match (item.start, item.end) {
        (Some(s), Some(e)) => Some(f("From {a0} until {a1}", &[("a0", &time::day_time(s)), ("a1", &time::day_time(e))])),
        (Some(s), None) => Some(f("Since {a0}", &[("a0", &time::day_time(s))])),
        (None, Some(e)) => Some(f("Until {a0}", &[("a0", &time::day_time(e))])),
        _ => None,
    }
}

fn badges_row(item: &Disruption) -> Option<gtk::Box> {
    if item.lines.is_empty() {
        return None;
    }
    let r = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    for k in item.lines.iter().take(8) {
        r.append(&key_badge(k, false, 32));
    }
    Some(r)
}

/// One disruption in full: title, lines, text and when it applies.
pub fn disruption_card(item: &Disruption) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    b.add_css_class("disruption-card");
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    head.append(&gtk::Image::builder().icon_name("dialog-warning-symbolic").css_classes(["warn-icon"]).build());
    head.append(&gtk::Label::builder().label(if item.title.trim().is_empty() { t("Disruption").to_string() } else { item.title.clone() }).wrap(true).xalign(0.0).hexpand(true).css_classes(["disruption-title"]).build());
    b.append(&head);
    if let Some(r) = badges_row(item) {
        b.append(&r);
    }
    if !item.text.trim().is_empty() {
        b.append(&widgets::text(&item.text, &[]));
    }
    if let Some(p) = period(item) {
        b.append(&widgets::text(&p, &["mono", "dim-label", "caption"]));
    }
    b
}

/// A disruption as a compact banner: icon and title, tap for the full text (trip pages).
pub fn disruption_banner(item: &Disruption) -> gtk::Widget {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    b.add_css_class("disruption-card");
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    head.append(&gtk::Image::builder().icon_name("dialog-warning-symbolic").css_classes(["warn-icon"]).build());
    head.append(&gtk::Label::builder().label(if item.title.trim().is_empty() { t("Disruption").to_string() } else { item.title.clone() }).wrap(true).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).xalign(0.0).hexpand(true).css_classes(["disruption-title"]).build());
    let arrow = gtk::Image::from_icon_name("pan-down-symbolic");
    arrow.add_css_class("dim-label");
    head.append(&arrow);
    b.append(&head);
    let short = gtk::Label::builder().label(&item.text).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["dim-label", "caption"]).visible(!item.text.trim().is_empty()).build();
    b.append(&short);
    let full = gtk::Box::new(gtk::Orientation::Vertical, 6);
    full.set_visible(false);
    if let Some(r) = badges_row(item) {
        full.append(&r);
    }
    if !item.text.trim().is_empty() {
        full.append(&widgets::text(&item.text, &[]));
    }
    if let Some(p) = period(item) {
        full.append(&widgets::text(&p, &["mono", "dim-label", "caption"]));
    }
    b.append(&full);
    let has_text = !item.text.trim().is_empty();
    let show = move |open: bool| {
        full.set_visible(open);
        short.set_visible(!open && has_text);
        arrow.set_icon_name(Some(if open { "pan-up-symbolic" } else { "pan-down-symbolic" }));
    };
    let key = format!("banner {}", item.identity());
    if is_unfolded(&key) {
        show(true);
    }
    let btn = widgets::row_button(&b, move || {
        let open = !is_unfolded(&key);
        set_unfolded(&key, open);
        show(open);
    });
    btn.set_tooltip_text(Some(t("Show disruption details")));
    btn.upcast()
}

/// The short disruption line under a departure: a warning and the first title ("+1" for more); tapping
/// it shows or hides the full messages in `details`.
pub fn disruption_marker(d: &Departure, items: &[Disruption], on_accent: bool, details: &gtk::Box) -> gtk::Button {
    let first = &items[0];
    let label = if !first.title.trim().is_empty() {
        first.title.clone()
    } else if let Some(l) = first.text.lines().next().filter(|l| !l.trim().is_empty()) {
        l.to_string()
    } else {
        t("Disruption").to_string()
    };
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 5);
    row.append(&gtk::Image::builder().icon_name("dialog-warning-symbolic").pixel_size(14).build());
    row.append(&gtk::Label::builder().label(&label).ellipsize(gtk::pango::EllipsizeMode::End).xalign(0.0).build());
    if items.len() > 1 {
        row.append(&gtk::Label::builder().label(f("+{a0}", &[("a0", &(items.len() - 1))])).css_classes(["mono"]).build());
    }
    let arrow = gtk::Image::builder().icon_name("pan-down-symbolic").pixel_size(14).build();
    row.append(&arrow);
    let b = gtk::Button::builder().child(&row).css_classes(["flat", "disruption-marker"]).halign(gtk::Align::Start).tooltip_text(t("Show disruption details")).build();
    if on_accent {
        b.add_css_class("on-accent");
    }
    for d in items {
        let c = widgets::card(&disruption_card(d), false);
        details.append(&c);
    }
    let details = details.clone();
    let show = move |b: &gtk::Button, open: bool| {
        details.set_visible(open);
        arrow.set_icon_name(Some(if open { "pan-up-symbolic" } else { "pan-down-symbolic" }));
        b.set_tooltip_text(Some(if open { t("Hide disruption details") } else { t("Show disruption details") }));
    };
    let key = format!("departure {}", d.match_key());
    show(&b, is_unfolded(&key));
    b.connect_clicked(move |b| {
        let open = !is_unfolded(&key);
        set_unfolded(&key, open);
        show(b, open);
    });
    b
}

// ---------------------------------------------------------------- departure rows

/// One departure: badge, destination (and vias), disruption marker, and the time on the right.
pub fn departure_row(d: &Departure, info: Option<&LineInfo>, now: i64, clock: bool, compact: bool, disruptions: &[Disruption], on_click: Option<Rc<dyn Fn()>>) -> gtk::Box {
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    row.add_css_class("departure-row");
    if compact {
        row.add_css_class("compact");
    }
    let badge = match info {
        Some(i) => line_badge(Some(i), "", false, 40),
        None => departure_badge(d, 40),
    };
    row.append(&badge);
    let mid = gtk::Box::new(gtk::Orientation::Vertical, 1);
    mid.set_hexpand(true);
    mid.set_valign(gtk::Align::Center);
    let dest = gtk::Label::builder().label(if d.destination.trim().is_empty() { t("Unknown destination").to_string() } else { d.destination.clone() }).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["departure-dest"]).build();
    if large_text() {
        dest.set_wrap(true);
        // (Inside a word when it must: a long name would make the page wider than the screen.)
        dest.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        dest.set_lines(3);
    }
    if d.cancelled {
        dest.add_css_class("strike");
        dest.add_css_class("dim-label");
    }
    mid.append(&dest);
    if !compact && !d.vias.is_empty() {
        mid.append(&gtk::Label::builder().label(f("via {a0}", &[("a0", &d.vias.join(", "))])).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["departure-sub"]).build());
    }
    row.append(&mid);
    let time = departure_time(d, now, clock, compact);
    if large_text() && d.line_key().is_none() {
        // (Another operator's: "IC 1532" and the time left two letters a line for where it goes.)
        time.set_halign(gtk::Align::End);
        mid.append(&time);
    } else {
        row.append(&time);
    }
    match on_click {
        Some(cb) => {
            let b = widgets::row_button(&row, move || cb());
            outer.append(&b);
        }
        None => outer.append(&row),
    }
    if !disruptions.is_empty() {
        let details = gtk::Box::new(gtk::Orientation::Vertical, 8);
        details.set_margin_start(16);
        details.set_margin_end(16);
        details.set_margin_bottom(10);
        let m = disruption_marker(d, disruptions, false, &details);
        m.set_margin_start(16 + 54);
        m.set_margin_top(0);
        outer.append(&m);
        outer.append(&details);
    }
    outer
}

// ---------------------------------------------------------------- the hero

thread_local! {
    /// The rings drawn lately (by what they say), with the second they were last drawn.
    static RINGS: std::cell::RefCell<std::collections::HashMap<String, i64>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// How long a ring counts as "still on screen" after it was drawn (the boards redraw every 10 s).
const RING_KEPT_S: i64 = 15;

/// True when no ring saying `key` was drawn in the last [RING_KEPT_S] seconds (so this one fills up
/// from empty); either way it is noted as drawn now.
fn ring_is_new(key: &str) -> bool {
    ring_is_new_at(key, gtk::glib::monotonic_time() / 1_000_000)
}

fn ring_is_new_at(key: &str, now: i64) -> bool {
    RINGS.with(|m| {
        let mut m = m.borrow_mut();
        m.retain(|_, t| now - *t < RING_KEPT_S);
        m.insert(key.to_string(), now).is_none()
    })
}

/// A ring that fills as the departure gets closer (CtrlHeroRing), with the minutes inside: the share
/// in the accent, a sweep from the accent to a lighter tint and back, over soft wide strokes for the
/// glow. 236 by 236 with an 18 wide stroke, filling up over 0.9 s.
fn ring(fraction: f64, value: &str, unit: Option<&str>, label: &str) -> gtk::Overlay {
    const STROKE: f64 = 18.0;
    let da = gtk::DrawingArea::builder().content_width(236).content_height(236).halign(gtk::Align::Center).build();
    let target = fraction.clamp(0.0, 1.0);
    let shown = Rc::new(std::cell::Cell::new(0.0f64));
    let sh = shown.clone();
    da.set_draw_func(move |_, cr, w, h| {
        let pal = crate::theme::palette();
        let (w, h) = (w as f64, h as f64);
        let size = w.min(h);
        let r = size / 2.0 - STROKE / 2.0 - 8.0;
        let (cx, cy) = (w / 2.0, h / 2.0);
        let set = |c: crate::theme::Rgb, a: f64| cr.set_source_rgba(c.0 as f64, c.1 as f64, c.2 as f64, a);
        set(pal.ring_track, 1.0);
        cr.set_line_width(STROKE);
        cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();
        let sweep = sh.get() * std::f64::consts::TAU;
        if sweep <= 0.0 {
            return;
        }
        let start = -std::f64::consts::FRAC_PI_2;
        let light = pal.accent.lerp(crate::theme::Rgb(1.0, 1.0, 1.0), 0.45);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        // Drawn in short pieces so the colour runs along the ring: accent, lighter halfway round, accent.
        cr.set_line_width(STROKE);
        let n = ((sweep / std::f64::consts::TAU) * 120.0).ceil().max(1.0) as usize;
        for i in 0..n {
            let a0 = start + sweep * i as f64 / n as f64;
            let a1 = start + sweep * (i + 1) as f64 / n as f64;
            let pos = ((a0 + a1) / 2.0 - start) / std::f64::consts::TAU;
            let f = 1.0 - (pos * 2.0 - 1.0).abs();
            set(pal.accent.lerp(light, f as f32), 1.0);
            cr.set_line_cap(if i > 0 && i + 1 < n { gtk::cairo::LineCap::Butt } else { gtk::cairo::LineCap::Round });
            cr.arc(cx, cy, r, a0, a1 + 0.002);
            let _ = cr.stroke();
        }
    });
    // The glow: a copy of the lit part at 55% (35% in light) under the ring, blurred like Compose's
    // Modifier.blur(14.dp) (glow.rs).
    let sg = shown.clone();
    let glow = crate::ui::glow::Glow::new(&da, 14.0, move |cr, w, h| {
        let sweep = sg.get() * std::f64::consts::TAU;
        if sweep <= 0.0 {
            return;
        }
        let pal = crate::theme::palette();
        let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
        let r = w.min(h) as f64 / 2.0 - (STROKE / 2.0 + 8.0);
        let start = -std::f64::consts::FRAC_PI_2;
        let light = pal.accent.lerp(crate::theme::Rgb(1.0, 1.0, 1.0), 0.45);
        let alpha = if pal.dark { 0.55 } else { 0.35 };
        cr.set_line_width(STROKE);
        let n = ((sweep / std::f64::consts::TAU) * 120.0).ceil().max(1.0) as usize;
        for i in 0..n {
            let a0 = start + sweep * i as f64 / n as f64;
            let a1 = start + sweep * (i + 1) as f64 / n as f64;
            let f = 1.0 - (((a0 + a1) / 2.0 - start) / std::f64::consts::TAU * 2.0 - 1.0).abs();
            let c = pal.accent.lerp(light, f as f32);
            cr.set_source_rgba(c.0 as f64, c.1 as f64, c.2 as f64, alpha);
            cr.set_line_cap(if i > 0 && i + 1 < n { gtk::cairo::LineCap::Butt } else { gtk::cairo::LineCap::Round });
            cr.arc(cx, cy, r, a0, a1 + 0.002);
            let _ = cr.stroke();
        }
    });
    // Fills up like the Android ring (tween 900 ms) when it first shows, and is drawn again when the
    // palette changes. The boards are drawn anew every 10 seconds for the countdown: a ring that was
    // on screen a moment ago just takes its new length (filling up again each time kept the phone
    // drawing 120 pictures a second for a good part of every ten).
    if ring_is_new(&format!("{label}\u{1}{}", unit.unwrap_or(""))) {
        let begin = std::time::Instant::now();
        da.add_tick_callback(move |a, _| {
            let p = (begin.elapsed().as_secs_f64() / 0.9).min(1.0);
            shown.set(target * (1.0 - (1.0 - p).powi(3)));
            a.queue_draw();
            if p >= 1.0 { gtk::glib::ControlFlow::Break } else { gtk::glib::ControlFlow::Continue }
        });
    } else {
        shown.set(target);
    }
    crate::theme::redraw_on_change(&da);
    let inside = gtk::Box::new(gtk::Orientation::Vertical, 0);
    inside.set_halign(gtk::Align::Center);
    inside.set_valign(gtk::Align::Center);
    let num = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    num.set_halign(gtk::Align::Center);
    let v = gtk::Label::builder().label(value).css_classes(["hero-value"]).build();
    if value.chars().count() > 5 {
        v.add_css_class("long");
    }
    num.append(&v);
    if let Some(u) = unit {
        let ul = gtk::Label::builder().label(u).css_classes(["hero-unit"]).valign(gtk::Align::End).margin_bottom(10).build();
        num.append(&ul);
    }
    // Inside the ring also at large text ("Maintenant" ran over its edge).
    num.connect_map(|n| {
        let (room, wide) = (176, n.measure(gtk::Orientation::Horizontal, -1).1);
        if wide > room {
            let small = gtk::pango::AttrList::new();
            small.insert(gtk::pango::AttrFloat::new_scale(room as f64 / wide as f64));
            let mut c = n.first_child();
            while let Some(x) = c {
                if let Some(l) = x.downcast_ref::<gtk::Label>() {
                    l.set_attributes(Some(&small));
                }
                c = x.next_sibling();
            }
        }
    });
    inside.append(&num);
    inside.append(&gtk::Label::builder().label(label).css_classes(["hero-label"]).justify(gtk::Justification::Center).wrap(true).max_width_chars(18).build());
    let o = gtk::Overlay::new();
    o.set_child(Some(&glow));
    o.add_overlay(&inside);
    o.set_halign(gtk::Align::Center);
    o
}

fn status_text(d: &Departure) -> String {
    let delay = d.delay_minutes();
    if d.cancelled {
        t("Cancelled").into()
    } else if let Some(x) = delay.filter(|x| *x > 0) {
        f("+{a0} min late", &[("a0", &x)])
    } else if let Some(x) = delay.filter(|x| *x < 0) {
        f("{a0} min early", &[("a0", &-x)])
    } else if d.live {
        t("On time").into()
    } else {
        t("Timetable").into()
    }
}

/// The next bus or tram. With `accent` (your first stop, a stop page) the Pulse ring hero; otherwise
/// the same on a surface card: line and destination with a LIVE marker, the countdown in big mono
/// numbers, the clock time and delay, and a small progress track.
pub fn next_hero(d: &Departure, info: Option<&LineInfo>, now: i64, clock: bool, accent: bool, disruptions: &[Disruption], on_click: Option<Rc<dyn Fn()>>) -> gtk::Box {
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let minutes = (d.time() - now).div_euclid(60);
    let (big, unit): (String, Option<String>) = if d.cancelled {
        (t("Cancelled").into(), None)
    } else if clock || minutes >= 60 {
        (time::clock(d.time()), None)
    } else if minutes <= 0 {
        (t("Now").into(), None)
    } else if accent {
        (minutes.to_string(), Some(format!(" {}", t("min"))))
    } else {
        (format!("{minutes:02}"), Some(format!(" {}", t("min"))))
    };
    let number = info.map(|i| i.public_number.clone()).or_else(|| d.line.clone()).unwrap_or_default();
    let dest = if d.destination.trim().is_empty() { t("Unknown destination").to_string() } else { d.destination.clone() };
    let details = gtk::Box::new(gtk::Orientation::Vertical, 8);
    if accent {
        let label = [info.map(|i| kind_name(Some(i)).to_string()), Some(number.clone())].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        let fraction = if d.cancelled { 0.0 } else { (1.0 - minutes as f64 / 30.0).clamp(0.0, 1.0) };
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.append(&ring(fraction, &big, unit.as_deref(), &label));
        let line = gtk::Label::builder().label(&dest).css_classes(["hero-line"]).wrap(true).justify(gtk::Justification::Center).margin_top(10).build();
        if d.cancelled {
            line.add_css_class("strike");
        }
        body.append(&line);
        let sub = format!("{}, {}{}", time::clock(d.time()), status_text(d), if d.live { format!(", {}", t("Live")) } else { String::new() });
        body.append(&gtk::Label::builder().label(sub).css_classes(["hero-sub"]).wrap(true).justify(gtk::Justification::Center).build());
        match on_click {
            Some(cb) => {
                let b = widgets::row_button(&body, move || cb());
                b.add_css_class("hero-tap");
                outer.append(&b);
            }
            None => outer.append(&body),
        }
        if !disruptions.is_empty() {
            let m = disruption_marker(d, disruptions, false, &details);
            m.set_halign(gtk::Align::Center);
            outer.append(&m);
        }
    } else {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 14);
        card.add_css_class("hero-card");
        card.add_css_class("next-card");
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        top.append(&gtk::Label::builder().label(&number).css_classes(["next-badge"]).valign(gtk::Align::Center).build());
        let title = [info.map(|i| kind_name(Some(i)).to_string()), Some(dest.clone())].into_iter().flatten().collect::<Vec<_>>().join(" → ");
        let tl = gtk::Label::builder().label(title).wrap(true).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).xalign(0.0).hexpand(true).css_classes(["heading"]).build();
        if d.cancelled {
            tl.add_css_class("strike");
        }
        top.append(&tl);
        let tag = gtk::Label::builder().label(if d.live { format!("● {}", t("Live")).to_uppercase() } else { t("Timetable").to_uppercase() }).css_classes(["live-tag"]).valign(gtk::Align::Center).build();
        if !d.live {
            tag.add_css_class("timetable");
        }
        // Large text: the marker, and the time and delay, on lines of their own; next to the rest
        // they made the card wider than the screen.
        let large = large_text();
        if large {
            tag.set_halign(gtk::Align::Start);
            card.append(&top);
            card.append(&tag);
        } else {
            top.append(&tag);
            card.append(&top);
        }
        let mid = gtk::Box::new(if large { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal }, 0);
        let nb = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        nb.set_hexpand(true);
        let bl = gtk::Label::builder().label(&big).css_classes(["next-big"]).build();
        if big.chars().count() > 5 {
            bl.add_css_class("long");
        }
        nb.append(&bl);
        if let Some(u) = &unit {
            nb.append(&gtk::Label::builder().label(u).css_classes(["next-unit"]).valign(gtk::Align::End).margin_bottom(6).build());
        }
        mid.append(&nb);
        let right = gtk::Box::new(gtk::Orientation::Vertical, 0);
        right.set_valign(gtk::Align::End);
        let side = if large { 0.0 } else { 1.0 };
        right.append(&gtk::Label::builder().label(time::clock(d.time())).css_classes(["mono", "dim-label"]).xalign(side).build());
        right.append(&gtk::Label::builder().label(status_text(d)).css_classes(["mono", "dim-label"]).xalign(side).wrap(large).build());
        mid.append(&right);
        card.append(&mid);
        if !disruptions.is_empty() {
            card.append(&disruption_marker(d, disruptions, false, &details));
        }
        // Stop, ride, destination: the first part filled while it's on its way.
        let track = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        track.append(&gtk::Box::builder().css_classes(["track-dot"]).valign(gtk::Align::Center).build());
        track.append(&gtk::Box::builder().css_classes(["track-filled"]).hexpand(true).valign(gtk::Align::Center).build());
        track.append(&gtk::Box::builder().css_classes(["track-ring"]).valign(gtk::Align::Center).build());
        let rest = gtk::Box::builder().css_classes(["track-empty"]).hexpand(true).valign(gtk::Align::Center).build();
        track.append(&rest);
        track.append(&gtk::Box::builder().css_classes(["track-ring", "muted"]).valign(gtk::Align::Center).build());
        card.append(&track);
        match on_click {
            Some(cb) => {
                let b = widgets::row_button(&card, move || cb());
                b.add_css_class("hero-tap");
                outer.append(&b);
            }
            None => outer.append(&card),
        }
    }
    outer.append(&details);
    outer
}

// ---------------------------------------------------------------- the rest

/// A service alert from De Lijn's live feed: its title, tap for the full text.
pub fn live_alert_card(a: &RtAlert, language: &str) -> gtk::Widget {
    let header = pick_text(&a.header, language);
    let body = pick_text(&a.description, language).filter(|b| Some(b) != header.as_ref());
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    b.add_css_class("disruption-card");
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    head.append(&gtk::Image::builder().icon_name("lijn-campaign-symbolic").css_classes(["warn-icon"]).build());
    let title = gtk::Label::builder().label(header.clone().or(body.clone()).unwrap_or_default()).wrap(true).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).xalign(0.0).hexpand(true).css_classes(["disruption-title"]).build();
    head.append(&title);
    b.append(&head);
    let full = widgets::text(body.as_deref().unwrap_or(""), &["dim-label", "caption"]);
    full.set_visible(false);
    b.append(&full);
    b.append(&widgets::text(t("De Lijn live feed"), &["dim-label", "caption"]));
    if body.is_some() && header.is_some() {
        let key = format!("alert {} {}", header.unwrap_or_default(), body.unwrap_or_default());
        let show = move |open: bool| {
            full.set_visible(open);
            title.set_lines(if open { -1 } else { 2 });
        };
        if is_unfolded(&key) {
            show(true);
        }
        let btn = widgets::row_button(&b, move || {
            let open = !is_unfolded(&key);
            set_unfolded(&key, open);
            show(open);
        });
        return widgets::card(&btn, false).upcast();
    }
    widgets::card(&b, false).upcast()
}

/// "UPDATED 14:03:21".
pub fn updated_line(at: i64) -> gtk::Label {
    gtk::Label::builder().label(f("Updated {a0}", &[("a0", &time::clock_seconds(at))]).to_uppercase()).css_classes(["updated"]).xalign(0.0).build()
}

/// Lines in a stable, readable order: short numbers first, then by number.
pub fn sort_lines(keys: &mut [LineKey]) {
    keys.sort_by_key(|k| {
        let n = lines::get(k).map(|i| i.public_number).unwrap_or_else(|| k.line.clone());
        (n.len(), n)
    });
}

/// Repaints `f` every 10 seconds while `owner` is on screen (so "4 min" counts down on its own).
pub fn tick_now(owner: &impl IsA<gtk::Widget>, f: impl Fn() + 'static) {
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    // Held weakly by the timer, kept by the owner (release.rs), so a closed screen stops it.
    let f = crate::ui::release::tie(owner, std::rc::Rc::new(f));
    glib::timeout_add_seconds_local(10, move || {
        let (Some(w), Some(f)) = (weak.upgrade(), f.upgrade()) else { return glib::ControlFlow::Break };
        if w.is_mapped() && !w.root().and_downcast::<gtk::Window>().is_some_and(|r| r.is_suspended()) {
            f();
        }
        glib::ControlFlow::Continue
    });
}

#[cfg(test)]
mod ring_tests {
    use super::*;

    #[test]
    fn a_ring_fills_up_once_not_at_every_redraw() {
        assert!(ring_is_new_at("Tram 1\u{1}min", 100));
        // The countdown's redraws every 10 s, and the refresh every 30 s: no new fill.
        assert!(!ring_is_new_at("Tram 1\u{1}min", 110));
        assert!(!ring_is_new_at("Tram 1\u{1}min", 120));
        // Another ring is its own.
        assert!(ring_is_new_at("Bus 70\u{1}min", 121));
        // Gone from the screen for a while (another tab, the app behind another one): fills up again.
        assert!(ring_is_new_at("Tram 1\u{1}min", 120 + RING_KEPT_S));
        assert_eq!(RINGS.with(|m| m.borrow().len()), 2);
    }
}
