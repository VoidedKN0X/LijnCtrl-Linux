// SPDX-License-Identifier: GPL-3.0-only
//! The Plan tab (PlanScreen.kt, PlanState.kt, PickPlaceScreen.kt): a route from A to B, planned by
//! Transitous, leaving now, at a time or arriving by a time; Home and Work in one tap; recent routes.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;

use crate::api::delijn::{self, ApiStop, StopKey};
use crate::api::transitous::{self, Journey, PlaceResult, PlanPoint};
use crate::data::{lines, prefs, saved, shortcuts};
use crate::i18n::{f, p, t};
use crate::location::{self, Fix};
use crate::ui::window::Window;
use crate::ui::{number, transit, widgets};
use crate::{rt, time};

#[derive(Clone, Copy, PartialEq)]
pub enum TimeMode {
    Now,
    DepartAt,
    ArriveBy,
}

/// What's on the Plan tab: kept while the app runs, never saved.
pub struct PlanState {
    pub from: Option<PlanPoint>,
    pub to: Option<PlanPoint>,
    pub mode: TimeMode,
    pub time: Option<i64>,
    pub results: Option<Vec<Journey>>,
    pub error: Option<String>,
    pub planning: bool,
}

thread_local! {
    pub static STATE: RefCell<PlanState> = const { RefCell::new(PlanState { from: None, to: None, mode: TimeMode::Now, time: None, results: None, error: None, planning: false }) };
    static RENDER: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

fn render() {
    if let Some(f) = RENDER.with(|r| r.borrow().clone()) {
        f();
    }
}

pub fn results() -> Vec<Journey> {
    STATE.with(|s| s.borrow().results.clone().unwrap_or_default())
}

/// Sets `point` as the destination on the Plan tab and opens it ("Route here").
pub fn route_to(win: &Window, point: PlanPoint) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.to = Some(point);
        s.results = None;
        s.error = None;
        if s.from.is_none() {
            s.from = Some(PlanPoint::my_location());
        }
    });
    render();
    win.select_tab("plan");
}

/// From where you are to `place`, leaving now.
fn go_to(place: PlanPoint) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.from = Some(PlanPoint::my_location());
        s.to = Some(place);
        s.mode = TimeMode::Now;
        s.time = None;
        s.results = None;
        s.error = None;
    });
}

/// "Go home" / "Go to work": plan from where you are, now (or pick the place first, the first time).
pub fn go(win: &Window, slot: saved::Slot) {
    win.select_tab("plan");
    match saved::place(slot) {
        None => pick_place(win, false, Some(slot), true),
        Some(p) => {
            go_to(p.to_point());
            render();
            if prefs::load().use_transitous {
                plan(win);
            }
        }
    }
}

/// Plans the route (resolving "My location" first) and remembers it in the recent routes.
pub fn plan(win: &Window) {
    let (from, to, mode, at) = STATE.with(|s| {
        let s = s.borrow();
        (s.from.clone(), s.to.clone(), s.mode, s.time)
    });
    let (Some(from), Some(to)) = (from, to) else { return };
    if STATE.with(|s| s.borrow().planning) {
        return;
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.planning = true;
        s.error = None;
    });
    render();
    let _ = win;
    rt::spawn_local(async move {
        let mut here: Option<(f64, f64)> = None;
        let mut failed = None;
        for p in [&from, &to] {
            if p.is_my_location && here.is_none() {
                match location::current().await {
                    Fix::At(a, b) => here = Some((a, b)),
                    Fix::Off => failed = Some(t("LijnCtrl needs your location to plan from or to where you are.")),
                    Fix::NoFix => failed = Some(t("Couldn't find where you are")),
                }
            }
        }
        if let Some(e) = failed {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.error = Some(e.into());
                s.results = None;
                s.planning = false;
            });
            render();
            return;
        }
        let resolve = |p: &PlanPoint| {
            let mut p = p.clone();
            if p.is_my_location {
                if let Some((a, b)) = here {
                    p.lat = a;
                    p.lon = b;
                }
            }
            p
        };
        let (a, b) = (resolve(&from), resolve(&to));
        let when = if mode == TimeMode::Now { time::now() } else { at.unwrap_or_else(time::now) };
        let r = rt::run(async move {
            let list = transitous::plan(a, b, when, mode == TimeMode::ArriveBy, mode == TimeMode::Now).await?;
            lines::ensure(list.iter().flat_map(|j| j.legs.iter().filter_map(|l| l.line.clone())).collect()).await;
            anyhow::Ok(list)
        })
        .await;
        let ok = r.is_ok();
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.planning = false;
            match r {
                Ok(l) => s.results = Some(l),
                Err(e) => {
                    s.error = Some(crate::api::humanize(&e));
                    s.results = None;
                }
            }
        });
        // Remembers from and to as you chose them ("my location" stays "my location").
        if ok && prefs::load().plan_history {
            saved::add_history(&from, &to);
        }
        render();
    });
}

fn card() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.add_css_class("ctrl-card");
    b.set_overflow(gtk::Overflow::Hidden);
    b
}

fn end_row(icon: &str, label: &str, point: Option<&PlanPoint>, on: impl Fn() + 'static) -> gtk::Button {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    row.set_margin_start(16);
    row.set_margin_end(8);
    row.set_margin_top(12);
    row.set_margin_bottom(12);
    row.append(&gtk::Image::builder().icon_name(icon).css_classes(["accent-icon"]).build());
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    col.append(&widgets::label(label));
    let name = gtk::Label::builder().label(point.map(|p| p.name.clone()).unwrap_or_else(|| t("Choose a stop, address or place").into())).xalign(0.0).wrap(true).lines(4).ellipsize(gtk::pango::EllipsizeMode::End).build();
    if point.is_none() {
        name.add_css_class("dim-label");
    }
    col.append(&name);
    row.append(&col);
    widgets::row_button(&row, on)
}

fn duration_text(minutes: i64) -> String {
    if minutes < 60 { f("{a0} min", &[("a0", &minutes)]) } else { f("{a0} h {a1} min", &[("a0", &(minutes / 60)), ("a1", &(minutes % 60))]) }
}

/// A route in the results: times, length, changes, and the rides in order.
pub fn journey_card(j: &Journey, on: Option<Rc<dyn Fn()>>) -> gtk::Widget {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 10);
    b.set_margin_start(16);
    b.set_margin_end(16);
    b.set_margin_top(16);
    b.set_margin_bottom(16);
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let times = gtk::Label::builder().label(format!("{}  →  {}", time::day_time(j.start()), time::clock(j.end()))).css_classes(["journey-times"]).xalign(0.0).hexpand(true).build();
    let length = gtk::Label::builder().label(duration_text(j.minutes())).css_classes(["journey-duration"]).build();
    if transit::large_text() {
        // (Under each other when there is no room beside: the page was wider than the screen.)
        let both = adw::WrapBox::builder().child_spacing(6).hexpand(true).build();
        both.append(&times);
        both.append(&length);
        top.append(&both);
    } else {
        top.append(&times);
        top.append(&length);
    }
    if on.is_some() {
        top.append(&gtk::Image::builder().icon_name("go-next-symbolic").css_classes(["dim-label"]).build());
    }
    b.append(&top);
    let flow = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).column_spacing(6).row_spacing(6).max_children_per_line(20).build();
    for (i, leg) in j.legs.iter().enumerate() {
        if i > 0 {
            flow.append(&gtk::Image::builder().icon_name("go-next-symbolic").pixel_size(14).css_classes(["dim-label"]).build());
        }
        if leg.is_walk() {
            let w = gtk::Box::new(gtk::Orientation::Horizontal, 2);
            w.append(&gtk::Image::builder().icon_name("lijn-walk-symbolic").css_classes(["dim-label"]).build());
            w.append(&gtk::Label::builder().label(leg.minutes().to_string()).css_classes(["dim-label", "caption"]).build());
            flow.append(&w);
        } else {
            let info = crate::ui::route_map::leg_badge_info(leg);
            flow.append(&transit::line_badge(info.as_ref(), leg.badge.as_deref().unwrap_or("?"), false, 36));
        }
    }
    b.append(&flow);
    let first_ride = j.legs.iter().find(|l| !l.is_walk());
    let sub = [
        Some(if j.walk_only() { t("Walk only").to_string() } else { p("{n} change", "{n} changes", j.transfers() as i64, &[]) }),
        first_ride.map(|r| f("board at {a0} at {a1}", &[("a0", &r.from_name), ("a1", &time::clock(r.start))])),
        if j.legs.iter().any(|l| l.live) { Some(t("Live").to_string()) } else { None },
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    b.append(&gtk::Label::builder().label(sub).xalign(0.0).wrap(true).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["dim-label", "caption"]).build());
    let c = card();
    match on {
        Some(cb) => {
            c.append(&widgets::row_button(&b, move || cb()));
        }
        None => c.append(&b),
    }
    c.upcast()
}

/// A Home or Work button: tap to plan from where you are to there, now; ⋮ to change or remove it.
fn quick_place(win: &Window, slot: saved::Slot) -> gtk::Box {
    let place = saved::place(slot);
    let c = card();
    c.set_hexpand(true);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.add_css_class("quick-place");
    row.append(&gtk::Image::builder().icon_name(if slot == saved::Slot::Home { "go-home-symbolic" } else { "lijn-work-symbolic" }).css_classes(["accent-icon"]).build());
    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    col.set_hexpand(true);
    col.append(&gtk::Label::builder().label(if slot == saved::Slot::Home { t("Go home") } else { t("Go to work") }).xalign(0.0).wrap(true).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["heading"]).build());
    col.append(&gtk::Label::builder().label(place.as_ref().map(|p| p.name.clone()).unwrap_or_else(|| t("Tap to set").into())).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["dim-label", "caption"]).build());
    row.append(&col);
    let w = win.clone();
    let b = widgets::row_button(&row, move || go(&w, slot));
    // Long-press (or right-click) to change or remove it.
    let mut items: Vec<(String, bool, Rc<dyn Fn()>)> = vec![];
    let w = win.clone();
    items.push((t("Change").into(), false, Rc::new(move || pick_place(&w, false, Some(slot), false))));
    let (w, on) = (win.clone(), shortcuts::pinned(slot));
    items.push((if on { t("Remove from home screen") } else { t("Add to home screen") }.into(), false, Rc::new(move || {
        let ok = if on { shortcuts::unpin(slot) } else { shortcuts::pin(slot) };
        w.toast(match (ok, on) {
            (true, false) => t("Added. It's among your apps"),
            (true, true) => t("Removed from the home screen"),
            (false, _) => t("Couldn't change the home screen"),
        });
        render();
    })));
    if place.is_some() {
        items.push((t("Remove").into(), true, Rc::new(move || saved::set_place(slot, None))));
    }
    let pop = widgets::menu_popover(items);
    pop.set_parent(&b);
    let hold = gtk::GestureLongPress::new();
    let p2 = pop.clone();
    hold.connect_pressed(move |g, _, _| {
        crate::haptic::haptic(crate::app_id(), crate::haptic::FIRM);
        g.set_state(gtk::EventSequenceState::Claimed);
        p2.popup();
    });
    b.add_controller(hold);
    let right = gtk::GestureClick::builder().button(3).build();
    let p3 = pop.clone();
    right.connect_pressed(move |_, _, _, _| p3.popup());
    b.add_controller(right);
    b.connect_destroy(move |_| pop.unparent());
    c.append(&b);
    c
}

/// A card with an icon, a title and a smaller line under it.
fn action_card(icon: &str, label: &str, detail: &str, chevron: bool, on: impl Fn() + 'static) -> gtk::Box {
    let c = card();
    c.set_hexpand(true);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.add_css_class("quick-place");
    row.append(&gtk::Image::builder().icon_name(icon).css_classes(["accent-icon"]).build());
    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    col.append(&gtk::Label::builder().label(label).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["heading"]).build());
    let d = gtk::Label::builder().label(detail).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["dim-label", "caption"]).build();
    col.append(&d);
    row.append(&col);
    if chevron {
        // The full width: both times fit, on two lines at large text.
        d.set_wrap(true);
        d.set_lines(2);
        col.set_hexpand(true);
        row.append(&gtk::Image::builder().icon_name("go-next-symbolic").css_classes(["dim-label"]).build());
    }
    c.append(&widgets::row_button(&row, on));
    c
}

/// "Home → Work" or "Work → Home": your two saved places, leaving now.
fn between(win: &Window, label: &str, a: saved::SavedPoint, b: saved::SavedPoint) -> gtk::Box {
    let w = win.clone();
    action_card("lijn-directions-symbolic", label, &format!("{} → {}", a.name, b.name), false, move || go_between(&w, &a, &b))
}

fn go_between(win: &Window, a: &saved::SavedPoint, b: &saved::SavedPoint) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.from = Some(a.to_point());
        s.to = Some(b.to_point());
        s.mode = TimeMode::Now;
        s.time = None;
        s.results = None;
        s.error = None;
    });
    render();
    if prefs::load().use_transitous {
        plan(win);
    }
}

/// A tapped leave reminder: the way to work or back home, leaving now.
pub fn commute(win: &Window, to_work: bool) {
    win.select_tab("plan");
    if let (Some(h), Some(w)) = (saved::place(saved::Slot::Home), saved::place(saved::Slot::Work)) {
        let (a, b) = if to_work { (h, w) } else { (w, h) };
        go_between(win, &a, &b);
    }
}

/// The card that opens the leave reminders, with the times that are on.
fn reminders_card(win: &Window) -> gtk::Box {
    let on: Vec<String> = saved::read(crate::leave::active).unwrap_or_default().iter().map(|r| format!("{} {}", if r.to_work { t("Home → Work") } else { t("Work → Home") }, r.clock())).collect();
    let detail = if on.is_empty() { t("Off").to_string() } else { on.join(" · ") };
    let w = win.clone();
    action_card("lijn-bell-symbolic", t("Leave reminders"), &detail, true, move || crate::ui::leave::open(&w))
}

/// Picks a day and a clock time (Belgian time).
fn pick_date(win: &Window) {
    let at = STATE.with(|s| s.borrow().time).unwrap_or_else(time::now);
    let l = time::local(at);
    let d = adw::AlertDialog::new(None, None);
    let Ok(day) = gtk::glib::DateTime::from_utc(l.date.y as i32, l.date.m as i32, l.date.d as i32, 12, 0, 0.0) else { return };
    let cal = super::month::Month::new(&day, time::format_date, [t("Previous year"), t("Previous month"), t("Next month"), t("Next year")], t("Today"));
    d.set_extra_child(Some(cal.widget()));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", t("OK"))]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_close_response("cancel");
    d.connect_response(None, move |_, r| {
        if r != "ok" {
            return;
        }
        let sel = cal.date();
        let date = time::Date { y: sel.year() as i64, m: sel.month() as u32, d: sel.day_of_month() as u32 };
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.time = Some(time::at(date, l.hour, l.minute));
            s.results = None;
        });
        render();
    });
    d.present(Some(win.widget()));
}

fn pick_time(win: &Window) {
    let at = STATE.with(|s| s.borrow().time).unwrap_or_else(time::now);
    let l = time::local(at);
    clock_dialog(win, l.hour, l.minute, move |h, m| {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.time = Some(time::at(l.date, h, m));
            s.results = None;
        });
        render();
    });
}

/// Asks for a clock time, from [hour]:[minute].
pub fn clock_dialog(win: &Window, hour: u32, minute: u32, on: impl Fn(u32, u32) + 'static) {
    let d = adw::AlertDialog::new(None, None);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_halign(gtk::Align::Center);
    let (h, hour) = number::clock(0.0, 23.0, hour as f64);
    let (m, minute) = number::clock(0.0, 59.0, minute as f64);
    // (GTK's own field opens no keyboard when it is tapped.)
    crate::ui::passing::by(&h);
    crate::ui::passing::by(&m);
    row.append(&h);
    row.append(&gtk::Label::builder().label(":").css_classes(["title-1"]).build());
    row.append(&m);
    // Why what is typed can't be taken.
    let below = gtk::Label::builder().css_classes(["error-text"]).wrap(true).justify(gtk::Justification::Center).build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    content.append(&row);
    content.append(&below);
    d.set_extra_child(Some(&content));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", t("OK"))]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_close_response("cancel");
    for field in [&hour, &minute] {
        let (hour, minute, below, d) = (hour.clone(), minute.clone(), below.clone(), d.downgrade());
        field.on_change(move || {
            let time = number::time(&hour, &minute);
            below.set_label(&match &time {
                Ok(_) => String::new(),
                Err(typed) => f("There is no time {time}.", &[("time", typed)]),
            });
            if let Some(d) = d.upgrade() {
                d.set_response_enabled("ok", time.is_ok());
            }
        });
    }
    d.connect_response(None, move |_, r| {
        if let ("ok", Ok((h, m))) = (r, number::time(&hour, &minute)) {
            on(h, m);
        }
    });
    d.present(Some(win.widget()));
}

fn history_row(h: &saved::PlanHistoryEntry, on: impl Fn() + 'static) -> gtk::Box {
    let label = |p: &saved::SavedPoint| if p.is_my_location { t("My location").to_string() } else { p.name.clone() };
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let inner = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    inner.set_margin_start(16);
    inner.set_margin_top(6);
    inner.set_margin_bottom(6);
    inner.append(&gtk::Image::builder().icon_name("document-open-recent-symbolic").css_classes(["accent-icon"]).build());
    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    col.append(&gtk::Label::builder().label(label(&h.from)).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).build());
    col.append(&gtk::Label::builder().label(format!("→ {}", label(&h.to))).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).build());
    col.append(&gtk::Label::builder().label(time::day_time(h.planned_at / 1000)).xalign(0.0).css_classes(["mono", "dim-label", "caption"]).build());
    inner.append(&col);
    row.append(&widgets::row_button(&inner, on));
    let key = h.key();
    let rm = widgets::icon_button("window-close-symbolic", t("Remove from history"), move |_| saved::remove_history(&key));
    rm.set_valign(gtk::Align::Center);
    row.append(&rm);
    row
}

pub fn tab(win: &Window) -> gtk::Widget {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&crate::ui::home::tab_header(win, t("Plan"), None));
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.set_margin_start(20);
    body.set_margin_end(20);
    body.set_margin_bottom(24 + widgets::BOTTOM_CLEARANCE);
    root.append(&widgets::scroll(&body));
    let r: Rc<dyn Fn()> = {
        let (win, body) = (win.clone(), body.clone());
        Rc::new(move || {
            widgets::clear(&body);
            let pr = prefs::load();
            let (from, to, mode, at, results, error, planning) = STATE.with(|s| {
                let s = s.borrow();
                (s.from.clone(), s.to.clone(), s.mode, s.time, s.results.clone(), s.error.clone(), s.planning)
            });
            // From and to, with a swap button.
            let c = card();
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            let ends = gtk::Box::new(gtk::Orientation::Vertical, 0);
            ends.set_hexpand(true);
            let w = win.clone();
            ends.append(&end_row("lijn-origin-symbolic", t("From"), from.as_ref(), move || pick_place(&w, true, None, false)));
            ends.append(&widgets::divider());
            let w = win.clone();
            ends.append(&end_row("lijn-flag-symbolic", t("To"), to.as_ref(), move || pick_place(&w, false, None, false)));
            row.append(&ends);
            let swap = widgets::icon_button("lijn-swap-symbolic", t("Swap"), |_| {
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    let f = s.from.take();
                    s.from = s.to.take();
                    s.to = f;
                    s.results = None;
                });
                render();
            });
            swap.set_valign(gtk::Align::Center);
            swap.set_margin_end(6);
            row.append(&swap);
            c.append(&row);
            body.append(&c);
            // One tap: from where you are to Home or Work, leaving now.
            let quick = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            quick.set_homogeneous(true);
            quick.append(&quick_place(&win, saved::Slot::Home));
            quick.append(&quick_place(&win, saved::Slot::Work));
            body.append(&quick);
            // Between Home and Work, either way, leaving now: once both are saved.
            if let (Some(h), Some(w)) = (saved::place(saved::Slot::Home), saved::place(saved::Slot::Work)) {
                let r2 = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                r2.set_homogeneous(true);
                r2.append(&between(&win, t("Home → Work"), h.clone(), w.clone()));
                r2.append(&between(&win, t("Work → Home"), w, h));
                body.append(&r2);
                body.append(&reminders_card(&win));
            }
            let modes = vec![(0usize, t("Leave now").to_string()), (1, t("Leave at").to_string()), (2, t("Arrive by").to_string())];
            let sel = match mode {
                TimeMode::Now => 0,
                TimeMode::DepartAt => 1,
                TimeMode::ArriveBy => 2,
            };
            let chips = widgets::chips(modes, Some(sel), |i| {
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    s.mode = match i {
                        1 => TimeMode::DepartAt,
                        2 => TimeMode::ArriveBy,
                        _ => TimeMode::Now,
                    };
                    if s.mode != TimeMode::Now && s.time.is_none() {
                        s.time = Some(time::now());
                    }
                });
                gtk::glib::idle_add_local_once(render);
            });
            body.append(&chips);
            if mode != TimeMode::Now {
                let at = at.unwrap_or_else(time::now);
                let r3 = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                let w = win.clone();
                r3.append(&widgets::secondary(&time::relative_day(time::local(at).date), Some("x-office-calendar-symbolic"), move |_| pick_date(&w)));
                let w = win.clone();
                r3.append(&widgets::secondary(&time::clock(at), Some("preferences-system-time-symbolic"), move |_| pick_time(&w)));
                body.append(&r3);
            }
            if !pr.use_transitous {
                // Routes come from Transitous: asked once, here or at setup, because it receives where you're going.
                let b = gtk::Box::new(gtk::Orientation::Vertical, 8);
                b.add_css_class("prompt-card");
                b.append(&gtk::Label::builder().label(t("Plan routes with Transitous")).xalign(0.0).wrap(true).css_classes(["title-4"]).build());
                b.append(&widgets::text(t("Routes are planned by Transitous (transitous.org), a free, open-source community planner with every operator in Belgium, trains included, and live delays. It receives the start and end of each route you plan, and also finds addresses and places for you. You can turn it off again in Settings."), &["dim-label"]));
                b.append(&widgets::cta(t("Turn on Transitous"), Some("lijn-directions-symbolic"), |_| {
                    prefs::update(|p| p.use_transitous = true);
                }));
                body.append(&widgets::card(&b, false));
            } else {
                let w = win.clone();
                let btn = widgets::cta(if planning { t("Planning…") } else { t("Plan route") }, Some("lijn-directions-symbolic"), move |_| plan(&w));
                btn.set_sensitive(from.is_some() && to.is_some() && !planning);
                body.append(&btn);
                let note = gtk::Button::builder().css_classes(["flat", "row-button"]).build();
                note.set_child(Some(&widgets::text(t("Planned by Transitous: every operator in Belgium, with live delays. The start and end of your route are sent to transitous.org. Change this in Settings."), &["dim-label", "caption"])));
                let w = win.clone();
                note.connect_clicked(move |_| crate::ui::settings::open(&w));
                body.append(&note);
            }
            if let Some(e) = &error {
                body.append(&widgets::text(e, &["error-text"]));
                return;
            }
            match &results {
                None => {
                    let history = saved::get().history;
                    if !planning && pr.plan_history && !history.is_empty() {
                        let hr = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                        let l = widgets::label(t("Recent routes"));
                        l.set_hexpand(true);
                        hr.append(&l);
                        let clear = gtk::Button::builder().label(t("Clear")).css_classes(["flat"]).build();
                        clear.connect_clicked(|_| saved::clear_history());
                        hr.append(&clear);
                        body.append(&hr);
                        let c = card();
                        for (i, h) in history.iter().enumerate() {
                            if i > 0 {
                                c.append(&widgets::divider());
                            }
                            let (w, h2) = (win.clone(), h.clone());
                            c.append(&history_row(h, move || {
                                STATE.with(|s| {
                                    let mut s = s.borrow_mut();
                                    s.from = Some(h2.from.to_point());
                                    s.to = Some(h2.to.to_point());
                                    s.results = None;
                                });
                                render();
                                plan(&w);
                            }));
                        }
                        body.append(&c);
                    }
                }
                Some(list) if list.is_empty() => {
                    body.append(&widgets::empty("lijn-directions-symbolic", t("No routes found"), Some(t("Transitous found nothing for this time. Try another time or places a bit further apart."))));
                }
                Some(list) => {
                    if list.iter().any(|j| j.legs.iter().any(|l| l.path.len() >= 2)) {
                        let hr = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                        let l = widgets::label(&p("{n} route", "{n} routes", list.len() as i64, &[]));
                        l.set_hexpand(true);
                        hr.append(&l);
                        let w = win.clone();
                        hr.append(&widgets::secondary(t("Map"), Some("lijn-map-symbolic"), move |_| crate::ui::journey::open_route_map(&w, 0)));
                        body.append(&hr);
                    }
                    for (i, j) in list.iter().enumerate() {
                        let w = win.clone();
                        body.append(&journey_card(j, Some(Rc::new(move || crate::ui::journey::open(&w, i)))));
                    }
                }
            }
        })
    };
    RENDER.with(|x| x.replace(Some(r.clone())));
    r();
    {
        let r = r.clone();
        saved::watch(&root, move || r());
    }
    {
        let r = r.clone();
        prefs::watch(&root, move |_| r());
    }
    root.upcast()
}

// ---------------------------------------------------------------- picking a place

fn pick_row(icon: &str, title: &str, detail: Option<&str>, on: impl Fn() + 'static) -> gtk::Button {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    row.set_margin_start(20);
    row.set_margin_end(20);
    row.set_margin_top(12);
    row.set_margin_bottom(12);
    row.append(&gtk::Image::builder().icon_name(icon).css_classes(["accent-icon"]).build());
    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    col.append(&gtk::Label::builder().label(title).xalign(0.0).wrap(true).lines(4).ellipsize(gtk::pango::EllipsizeMode::End).build());
    if let Some(d) = detail.filter(|d| !d.trim().is_empty()) {
        col.append(&gtk::Label::builder().label(d).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["dim-label", "caption"]).build());
    }
    row.append(&col);
    widgets::row_button(&row, on)
}

/// Picks the start or end of a route: where you are, Home, Work, a saved stop, or any stop, address
/// or place. With `save_as` it saves Home or Work instead (and with `then_plan` plans straight away).
pub fn pick_place(win: &Window, for_from: bool, save_as: Option<saved::Slot>, then_plan: bool) {
    let title = match save_as {
        Some(saved::Slot::Home) => t("Set Home"),
        Some(saved::Slot::Work) => t("Set Work"),
        None if for_from => t("From"),
        None => t("To"),
    };
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let entry = gtk::SearchEntry::builder().placeholder_text(t("Stop, address or place")).margin_start(20).margin_end(20).margin_top(4).build();
    crate::ui::hint::fits(&entry);
    root.append(&entry);
    let progress = gtk::ProgressBar::builder().margin_start(20).margin_end(20).margin_top(6).visible(false).build();
    root.append(&progress);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_bottom(32);
    root.append(&widgets::scroll(&body));
    let (page, _) = widgets::page(title, &root);

    let choose: Rc<dyn Fn(PlanPoint)> = {
        let win = win.clone();
        Rc::new(move |p: PlanPoint| {
            if let Some(slot) = save_as {
                // Saving Home or Work: stored, nothing changes on the Plan tab itself.
                saved::set_place(slot, Some(&p));
                win.pop();
                if then_plan && !p.is_my_location {
                    go_to(p);
                    render();
                    if prefs::load().use_transitous {
                        plan(&win);
                    }
                }
                return;
            }
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                if for_from {
                    s.from = Some(p);
                } else {
                    s.to = Some(p);
                }
                s.results = None;
                s.error = None;
            });
            render();
            win.pop();
        })
    };
    // Saved stops don't keep their position, so it's looked up when you pick one.
    let choose_stop: Rc<dyn Fn(StopKey, String, Option<String>)> = {
        let (win, choose) = (win.clone(), choose.clone());
        Rc::new(move |key: StopKey, name: String, town: Option<String>| {
            let (win, choose) = (win.clone(), choose.clone());
            rt::spawn_local(async move {
                let k = key.clone();
                match rt::run(async move { delijn::stop(&k).await }).await {
                    Ok(s) => match s.point() {
                        Some((a, b)) => choose(PlanPoint::at(&name, a, b, Some(key), s.municipality.clone().or(town))),
                        None => win.toast(t("De Lijn doesn't have a position for this stop")),
                    },
                    Err(e) => win.toast(&crate::api::humanize(&e)),
                }
            });
        })
    };
    let results: Rc<RefCell<(Vec<ApiStop>, Vec<PlaceResult>)>> = Rc::new(RefCell::new((vec![], vec![])));
    let query = Rc::new(RefCell::new(String::new()));
    let fill: Rc<dyn Fn()> = {
        let (body, results, query, choose, choose_stop) = (body.clone(), results.clone(), query.clone(), choose.clone(), choose_stop.clone());
        Rc::new(move || {
            widgets::clear(&body);
            let q = query.borrow().trim().to_string();
            if q.chars().count() < 2 {
                // "My location" can't be Home or Work: those need a fixed place.
                if save_as.is_none() {
                    let c = choose.clone();
                    body.append(&pick_row("find-location-symbolic", t("My location"), Some(t("Where you are when you plan")), move || c(PlanPoint::my_location())));
                    if let Some(h) = saved::place(saved::Slot::Home) {
                        let c = choose.clone();
                        let name = h.name.clone();
                        body.append(&pick_row("go-home-symbolic", t("Home"), Some(&name), move || c(h.to_point())));
                    }
                    if let Some(w) = saved::place(saved::Slot::Work) {
                        let c = choose.clone();
                        let name = w.name.clone();
                        body.append(&pick_row("lijn-work-symbolic", t("Work"), Some(&name), move || c(w.to_point())));
                    }
                }
                for s in saved::get().stops {
                    let detail = [s.nickname.as_ref().map(|_| s.name.clone()), s.municipality.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ");
                    let cs = choose_stop.clone();
                    let (k, title, town) = (s.key(), s.title(), s.municipality.clone());
                    body.append(&pick_row("starred-symbolic", &s.title(), Some(&detail), move || cs(k.clone(), title.clone(), town.clone())));
                }
                return;
            }
            if !prefs::load().use_transitous && q.chars().count() >= 3 {
                let pr = crate::ui::search::address_prompt();
                pr.set_margin_start(0);
                pr.set_margin_end(0);
                body.append(&pr);
            }
            let r = results.borrow();
            for pl in &r.1 {
                let c = choose.clone();
                let pl2 = pl.clone();
                body.append(&pick_row(crate::ui::search::place_icon(pl.kind), &pl.name, pl.detail.as_deref(), move || c(PlanPoint::at(&pl2.name, pl2.lat, pl2.lon, pl2.stop.clone(), pl2.detail.clone()))));
            }
            for s in &r.0 {
                let name = s.name.clone().unwrap_or(s.number.clone());
                let detail = [s.municipality.clone(), Some(f("Stop {a0}", &[("a0", &s.number)]))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
                let (c, cs, s2, name2) = (choose.clone(), choose_stop.clone(), s.clone(), name.clone());
                body.append(&pick_row("lijn-bus-symbolic", &name, Some(&detail), move || match s2.point() {
                    Some((a, b)) => c(PlanPoint::at(&name2, a, b, Some(s2.key()), s2.municipality.clone())),
                    None => cs(s2.key(), name2.clone(), s2.municipality.clone()),
                }));
            }
        })
    };
    fill();
    let generation = Rc::new(std::cell::Cell::new(0u64));
    {
        let (query, results, fill, generation, progress) = (query.clone(), results.clone(), fill.clone(), generation.clone(), progress.clone());
        entry.connect_search_changed(move |e| {
            let text: String = e.text().chars().take(80).collect();
            query.replace(text.clone());
            let g = generation.get() + 1;
            generation.set(g);
            let q = text.trim().to_string();
            if q.chars().count() < 2 {
                results.replace((vec![], vec![]));
                fill();
                return;
            }
            let (results, fill, generation, progress) = (results.clone(), fill.clone(), generation.clone(), progress.clone());
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(350), move || {
                if generation.get() != g {
                    return;
                }
                progress.set_visible(true);
                progress.pulse();
                let use_transitous = prefs::load().use_transitous;
                rt::spawn_local(async move {
                    let r = rt::run(async move {
                        let (st, pl) = futures_util::join!(crate::repo::search_stops_any_order(q.clone()), async {
                            if use_transitous && q.chars().count() >= 3 { transitous::geocode(q.clone(), 8).await.unwrap_or_default() } else { vec![] }
                        });
                        let mut stops = st.map(|r| r.stops).unwrap_or_default();
                        stops.truncate(25);
                        (stops, pl)
                    })
                    .await;
                    progress.set_visible(false);
                    if generation.get() == g {
                        results.replace(r);
                        fill();
                    }
                });
            });
        });
    }
    win.push(&page);
    entry.grab_focus();
}
