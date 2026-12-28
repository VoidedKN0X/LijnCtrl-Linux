// SPDX-License-Identifier: GPL-3.0-only
//! One stop (StopScreen.kt): its next departures, live where possible, the lines that call there,
//! today's disruptions and the live feed's service alerts; its full timetable (TimetableScreen.kt);
//! and departures at another operator's stop from Transitous (OtherStopScreen.kt).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;

use crate::api::delijn::{self, ApiDisruption, ApiStop, LineKey, StopKey};
use crate::api::departures::{self, Departure, Disruption};
use crate::api::gtfs::{self, RtAlert};
use crate::api::transitous::{self, LegMode, OtherDeparture, PlanPoint};
use crate::data::{lines, prefs, saved};
use crate::i18n::{f, t};
use crate::ui::window::Window;
use crate::ui::{transit, widgets};
use crate::{repo, rt, time};

#[derive(Default)]
struct State {
    info: Option<ApiStop>,
    served: Vec<LineKey>,
    disruptions: Vec<ApiDisruption>,
    live_alerts: Vec<RtAlert>,
    departures: Option<Vec<Departure>>,
    error: Option<String>,
    updated: Option<i64>,
    affecting: HashMap<String, Vec<Disruption>>,
}

pub fn open(win: &Window, key: StopKey, initial_name: Option<String>) {
    let state = Rc::new(RefCell::new(State::default()));
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_bottom(32);
    let (page, header) = widgets::page("", &widgets::scroll(&body));
    let star = gtk::Button::builder().css_classes(["flat"]).build();
    let route = widgets::icon_button("lijn-directions-symbolic", t("Route here"), |_| {});
    route.set_sensitive(false);
    let filter_btn = widgets::icon_button("lijn-filter-symbolic", t("Choose lines"), |_| {});
    filter_btn.set_visible(false);
    header.pack_end(&star);
    header.pack_end(&route);
    header.pack_end(&filter_btn);

    let title_of = {
        let (state, key, initial) = (state.clone(), key.clone(), initial_name.clone());
        move || -> (String, String) {
            let d = saved::get();
            let mine = d.stops.iter().find(|s| s.key() == key).cloned();
            let name = state.borrow().info.as_ref().and_then(|i| i.name.clone()).or_else(|| mine.as_ref().map(|s| s.name.clone())).or_else(|| initial.clone()).unwrap_or_else(|| key.number.clone());
            let title = mine.map(|s| s.title()).unwrap_or_else(|| name.clone());
            (name, title)
        }
    };
    let title_of = Rc::new(title_of);

    let retry: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let render: Rc<dyn Fn()> = {
        let (win, state, body, key, page, star, route, filter_btn, title_of, retry) = (win.clone(), state.clone(), body.clone(), key.clone(), page.clone(), star.clone(), route.clone(), filter_btn.clone(), title_of.clone(), retry.clone());
        Rc::new(move || {
            let (name, title) = title_of();
            page.set_title(&title);
            let d = saved::get();
            let is_saved = d.is_saved(&key);
            star.set_icon_name(if is_saved { "starred-symbolic" } else { "non-starred-symbolic" });
            star.set_tooltip_text(Some(if is_saved { t("Remove from Stops") } else { t("Add to Stops") }));
            if is_saved {
                star.add_css_class("accent-text");
            } else {
                star.remove_css_class("accent-text");
            }
            let filter = d.filter(&key);
            let st = state.borrow();
            route.set_sensitive(st.info.as_ref().and_then(|i| i.point()).is_some());
            filter_btn.set_visible(st.served.len() > 1);
            if filter.is_empty() {
                filter_btn.remove_css_class("accent-text");
            } else {
                filter_btn.add_css_class("accent-text");
            }
            widgets::clear(&body);
            let p = prefs::load();
            let now = time::now();
            // The stop: its number, town and accessibility; its full name under a nickname; copy the number.
            let head = gtk::Box::new(gtk::Orientation::Vertical, 6);
            head.set_margin_start(20);
            head.set_margin_end(20);
            head.set_margin_top(4);
            head.set_margin_bottom(4);
            let r = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let town = st.info.as_ref().and_then(|i| i.municipality.clone());
            r.append(&widgets::label(&[Some(f("Stop {a0}", &[("a0", &key.number)])), town].into_iter().flatten().collect::<Vec<_>>().join(" · ")));
            if st.info.as_ref().is_some_and(|i| !i.accessibility.is_empty()) {
                let a = gtk::Image::builder().icon_name("preferences-desktop-accessibility-symbolic").tooltip_text(t("Accessible stop")).css_classes(["dim-label"]).build();
                r.append(&a);
            }
            head.append(&r);
            if title != name {
                head.append(&widgets::text(&name, &["dim-label"]));
            }
            let copy = gtk::Button::builder().label(t("Copy stop number").to_uppercase()).css_classes(["flat", "link-label"]).halign(gtk::Align::Start).build();
            crate::ui::fit::button(&copy);
            {
                let (w, n) = (win.clone(), key.number.clone());
                copy.connect_clicked(move |_| widgets::copy(&w, &n));
            }
            head.append(&copy);
            body.append(&head);
            // The lines that call here.
            if !st.served.is_empty() {
                let flow = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).column_spacing(6).row_spacing(6).max_children_per_line(12).margin_start(20).margin_end(20).margin_top(4).margin_bottom(4).build();
                let mut keys = st.served.clone();
                transit::sort_lines(&mut keys);
                for k in keys {
                    let b = gtk::Button::builder().child(&transit::key_badge(&k, false, 36)).css_classes(["flat"]).build();
                    let w = win.clone();
                    b.connect_clicked(move |_| crate::ui::line::open(&w, k.clone(), None));
                    flow.append(&b);
                }
                body.append(&flow);
            }
            let language = p.message_language_key();
            for dis in &st.disruptions {
                let c = widgets::card(&transit::disruption_card(&departures::localized(dis, language)), false);
                c.set_margin_start(20);
                c.set_margin_end(20);
                c.set_margin_top(6);
                c.set_margin_bottom(6);
                body.append(&c);
            }
            for a in &st.live_alerts {
                let c = transit::live_alert_card(a, language);
                c.set_margin_start(20);
                c.set_margin_end(20);
                c.set_margin_top(6);
                c.set_margin_bottom(6);
                body.append(&c);
            }
            if !filter.is_empty() {
                let fr = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                fr.set_margin_start(20);
                fr.set_margin_end(20);
                fr.set_margin_top(8);
                let mut names: Vec<String> = filter.iter().map(|x| LineKey::parse(x).and_then(|k| lines::get(&k)).map(|i| i.public_number).unwrap_or_else(|| x.split('_').nth(1).unwrap_or(x).to_string())).collect();
                names.sort();
                let l = widgets::text(&f("Only lines {a0}", &[("a0", &names.join(", "))]), &["dim-label", "caption"]);
                l.set_hexpand(true);
                fr.append(&l);
                let all = gtk::Button::builder().label(t("Show all")).css_classes(["flat"]).build();
                let k = key.clone();
                all.connect_clicked(move |_| saved::set_filter(&k, vec![]));
                fr.append(&all);
                body.append(&fr);
            }
            let list: Option<Vec<Departure>> = st.departures.as_ref().map(|all| if filter.is_empty() { all.clone() } else { all.iter().filter(|d| d.line_key().is_some_and(|k| filter.contains(&k.to_string()))).cloned().collect() });
            let timetable_btn = || {
                let (w, k, title) = (win.clone(), key.clone(), title.clone());
                widgets::secondary(t("Full timetable"), Some("x-office-calendar-symbolic"), move |_| open_timetable(&w, k.clone(), Some(title.clone())))
            };
            match (&list, &st.error) {
                (None, None) => body.append(&widgets::loading()),
                (None, Some(e)) => {
                    let retry = retry.clone();
                    let v = widgets::empty_with_button("dialog-warning-symbolic", t("Couldn't load this"), Some(e), t("Retry"), move || {
                        let r_now = retry.borrow().clone();
                        if let Some(r) = r_now {
                            r();
                        }
                    });
                    body.append(&v);
                }
                (Some(l), _) if l.is_empty() => {
                    let v = widgets::empty("lijn-departures-symbolic", t("No departures coming up"), Some(t("Nothing leaves from this stop in the next while. Late at night, or on lines that don't run today, that's normal.")));
                    let b = timetable_btn();
                    b.set_halign(gtk::Align::Center);
                    v.set_child(Some(&b));
                    body.append(&v);
                }
                (Some(l), _) => {
                    let first = &l[0];
                    let open_trip = |d: &Departure| -> Option<Rc<dyn Fn()>> {
                        d.trip.as_ref()?;
                        let (w, d) = (win.clone(), d.clone().with_stop(&key.number));
                        Some(Rc::new(move || crate::ui::trip::open_departure(&w, &d)))
                    };
                    let info = first.line_key().and_then(|k| lines::get(&k));
                    let hero = transit::next_hero(first, info.as_ref(), now, p.clock_times(), true, st.affecting.get(&first.match_key()).map(|v| v.as_slice()).unwrap_or(&[]), open_trip(first));
                    hero.set_margin_start(20);
                    hero.set_margin_end(20);
                    hero.set_margin_top(6);
                    hero.set_margin_bottom(14);
                    body.append(&hero);
                    let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
                    rows.set_margin_start(20);
                    rows.set_margin_end(20);
                    for d in l.iter().skip(1) {
                        rows.append(&widgets::divider());
                        let info = d.line_key().and_then(|k| lines::get(&k));
                        rows.append(&transit::departure_row(d, info.as_ref(), now, p.clock_times(), false, st.affecting.get(&d.match_key()).map(|v| v.as_slice()).unwrap_or(&[]), open_trip(d)));
                    }
                    body.append(&rows);
                    let foot = gtk::Box::new(gtk::Orientation::Vertical, 6);
                    foot.set_margin_start(22);
                    foot.set_margin_end(22);
                    foot.set_margin_top(12);
                    let b = timetable_btn();
                    b.set_halign(gtk::Align::Start);
                    b.set_margin_bottom(10);
                    foot.append(&b);
                    if let Some(u) = st.updated {
                        foot.append(&transit::updated_line(u));
                    }
                    if let Some(e) = &st.error {
                        foot.append(&widgets::text(e, &["error-text", "caption"]));
                    }
                    foot.append(&widgets::text(t("Times in colour with the live mark come from the bus or tram's position. Others are the timetable."), &["dim-label", "caption"]));
                    body.append(&foot);
                }
            }
        })
    };
    let render = widgets::gently(render);

    // Live departures topped up with the timetable, with the disruptions that affect each one.
    let load: Rc<dyn Fn()> = {
        let (state, render, key) = (state.clone(), render.clone(), key.clone());
        Rc::new(move || {
            let (state, render, key) = (state.clone(), render.clone(), key.clone());
            let language = prefs::load().message_language_key().to_string();
            rt::spawn_local(async move {
                let r = rt::run(async move {
                    let r = repo::upcoming(&key, 30).await;
                    match r {
                        Ok(list) => {
                            lines::ensure(list.iter().filter_map(|d| d.line_key()).collect()).await;
                            let aff = repo::for_departures(key, list.clone(), language, true).await;
                            Ok((list, aff))
                        }
                        Err(e) => Err(crate::api::humanize(&e)),
                    }
                })
                .await;
                {
                    let mut s = state.borrow_mut();
                    match r {
                        Ok((list, aff)) => {
                            s.departures = Some(list);
                            s.error = None;
                            s.updated = Some(time::now());
                            s.affecting = aff;
                        }
                        Err(e) => s.error = Some(e),
                    }
                }
                render();
            });
        })
    };

    // Details that don't change from minute to minute: once per visit.
    {
        let (state, render, key) = (state.clone(), render.clone(), key.clone());
        rt::spawn_local(async move {
            let k2 = key.clone();
            let (info, served, dis, alerts) = rt::run(async move {
                let (a, b, c, d) = futures_util::join!(delijn::stop(&k2), delijn::stop_lines(&k2), delijn::stop_disruptions(&k2), delijn::stop_diversions(&k2));
                let mut served: Vec<LineKey> = b.unwrap_or_default().into_iter().map(|x| LineKey::new(x.entity, x.line)).collect();
                served.sort();
                served.dedup();
                let dis = departures::dedup(c.unwrap_or_default().into_iter().chain(d.unwrap_or_default()).collect());
                let mut keys = served.clone();
                keys.extend(dis.iter().flat_map(|x| x.line_directions.iter().map(|l| LineKey::new(l.entity.clone(), l.line.clone()))));
                lines::ensure(keys).await;
                let alerts = if gtfs::has_key() { gtfs::alerts_at(k2.number.clone()).await.unwrap_or_default() } else { vec![] };
                (a.ok(), served, dis, alerts)
            })
            .await;
            if let Some(i) = &info {
                saved::refresh_name(&key, i.name.as_deref(), i.municipality.as_deref());
            }
            {
                let mut s = state.borrow_mut();
                s.info = info;
                s.served = served;
                s.disruptions = dis;
                s.live_alerts = alerts;
            }
            render();
        });
    }
    {
        let (key, title_of, state) = (key.clone(), title_of.clone(), state.clone());
        star.connect_clicked(move |_| {
            let (name, _) = title_of();
            let town = state.borrow().info.as_ref().and_then(|i| i.municipality.clone());
            saved::toggle_stop(saved::SavedStop { entity: key.entity.clone(), number: key.number.clone(), name, municipality: town, nickname: None });
        });
    }
    {
        let (w, key, title_of, state) = (win.clone(), key.clone(), title_of.clone(), state.clone());
        route.connect_clicked(move |_| {
            let s = state.borrow();
            if let Some((lat, lon)) = s.info.as_ref().and_then(|i| i.point()) {
                let (_, title) = title_of();
                crate::ui::plan::route_to(&w, PlanPoint::at(&title, lat, lon, Some(key.clone()), s.info.as_ref().and_then(|i| i.municipality.clone())));
            }
        });
    }
    {
        let (w, key, state) = (win.clone(), key.clone(), state.clone());
        filter_btn.connect_clicked(move |_| edit_filter(&w, &key, &state.borrow().served));
    }
    retry.replace(Some(load.clone()));
    // `retry` holds the loader, which holds the screen: let go of it with the screen.
    {
        let retry = retry.clone();
        crate::ui::release::on_close(&page, move || drop(retry.take()));
    }
    render();
    load();
    {
        let load = load.clone();
        widgets::every(&body, crate::ui::stops::REFRESH_S, move || load());
    }
    {
        let render = render.clone();
        transit::tick_now(&body, move || render());
    }
    {
        let render = render.clone();
        saved::watch(&body, move || render());
    }
    win.push(&page);
}

/// "Choose lines": only the lines you tick are shown at this stop, here and on the Stops tab.
fn edit_filter(win: &Window, key: &StopKey, served: &[LineKey]) {
    let current = saved::get().filter(key);
    let d = adw::AlertDialog::new(Some(t("Choose lines")), Some(t("Only the lines you tick are shown at this stop, here and on the Stops tab.")));
    let list = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let mut keys = served.to_vec();
    transit::sort_lines(&mut keys);
    let mut checks = vec![];
    for k in &keys {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let c = gtk::CheckButton::builder().active(current.is_empty() || current.contains(&k.to_string())).can_target(false).build();
        row.append(&c);
        row.append(&transit::key_badge(k, false, 40));
        let desc = lines::get(k).and_then(|i| i.description).unwrap_or_default();
        row.append(&gtk::Label::builder().label(desc).wrap(true).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).xalign(0.0).css_classes(["dim-label", "caption"]).build());
        let c2 = c.clone();
        let click = gtk::GestureClick::new();
        click.connect_released(move |_, _, _, _| c2.set_active(!c2.is_active()));
        row.add_controller(click);
        list.append(&row);
        checks.push((k.to_string(), c));
    }
    let sc = gtk::ScrolledWindow::builder().child(&list).max_content_height(360).propagate_natural_height(true).hscrollbar_policy(gtk::PolicyType::Never).build();
    d.set_extra_child(Some(&sc));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", t("Save"))]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_close_response("cancel");
    let key = key.clone();
    d.connect_response(None, move |_, r| {
        if r != "ok" {
            return;
        }
        let picked: Vec<String> = checks.iter().filter(|(_, c)| c.is_active()).map(|(k, _)| k.clone()).collect();
        // All lines ticked (or none) means no filter.
        let save = if picked.is_empty() || picked.len() == checks.len() { vec![] } else { picked };
        saved::set_filter(&key, save);
    });
    d.present(Some(win.widget()));
}

// ---------------------------------------------------------------- the full timetable

/// A stop's full timetable for one day (today and the next six), per hour, with a filter per line.
pub fn open_timetable(win: &Window, key: StopKey, name: Option<String>) {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_bottom(32);
    let scroll = widgets::scroll(&body);
    let (page, _) = widgets::page(&f("Timetable: {a0}", &[("a0", &name.clone().unwrap_or_else(|| key.number.clone()))]), &scroll);
    let today = time::today();
    let days: Vec<time::Date> = (0..7).map(|i| today.plus(i)).collect();
    let day_index = Rc::new(std::cell::Cell::new(0usize));
    let line_filter: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let list: Rc<RefCell<Option<Result<Vec<Departure>, String>>>> = Rc::new(RefCell::new(None));
    let scrolled_once = Rc::new(std::cell::Cell::new(false));

    let render: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let load: Rc<dyn Fn()> = {
        let (key, list, day_index, render, days) = (key.clone(), list.clone(), day_index.clone(), render.clone(), days.clone());
        Rc::new(move || {
            list.replace(None);
            let r_now = render.borrow().clone();
            if let Some(r) = r_now {
                r();
            }
            let day = days[day_index.get()];
            let (key, list, render) = (key.clone(), list.clone(), render.clone());
            rt::spawn_local(async move {
                let r = rt::run(async move {
                    match repo::timetable(&key, day).await {
                        Ok(mut l) => {
                            l.sort_by_key(|d| d.scheduled);
                            lines::ensure(l.iter().filter_map(|d| d.line_key()).collect()).await;
                            Ok(l)
                        }
                        Err(e) => Err(crate::api::humanize(&e)),
                    }
                })
                .await;
                list.replace(Some(r));
                let r_now = render.borrow().clone();
                if let Some(r) = r_now {
                    r();
                }
            });
        })
    };
    let r: Rc<dyn Fn()> = {
        let (win, body, days, day_index, line_filter, list, load, scroll, scrolled_once, key) = (win.clone(), body.clone(), days.clone(), day_index.clone(), line_filter.clone(), list.clone(), load.clone(), scroll.clone(), scrolled_once.clone(), key.clone());
        let me: Rc<RefCell<Option<Rc<dyn Fn()>>>> = render.clone();
        Rc::new(move || {
            widgets::clear(&body);
            let items: Vec<(usize, String)> = days.iter().enumerate().map(|(i, d)| (i, time::relative_day(*d))).collect();
            let (di, load2, sc) = (day_index.clone(), load.clone(), scrolled_once.clone());
            body.append(&widgets::chips(items, Some(day_index.get()), move |i| {
                if di.get() != i {
                    di.set(i);
                    sc.set(false);
                    load2();
                }
            }));
            let state = list.borrow();
            let all: Vec<Departure> = match &*state {
                Some(Ok(l)) => l.clone(),
                _ => vec![],
            };
            let mut keys: Vec<LineKey> = all.iter().filter_map(|d| d.line_key()).collect();
            keys.sort();
            keys.dedup();
            if keys.len() > 1 {
                keys.sort_by_key(|k| lines::get(k).map(|i| format!("{:0>4}", i.public_number)).unwrap_or_else(|| k.line.clone()));
                let chips = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                chips.add_css_class("filter-chips");
                chips.set_margin_start(14);
                chips.set_margin_end(14);
                chips.set_margin_bottom(6);
                let all_btn = gtk::ToggleButton::builder().label(t("All lines")).active(line_filter.borrow().is_none()).build();
                {
                    let (lf, me) = (line_filter.clone(), me.clone());
                    all_btn.connect_clicked(move |_| {
                        lf.replace(None);
                        let r_now = me.borrow().clone();
                        if let Some(r) = r_now {
                            gtk::glib::idle_add_local_once(move || r());
                        }
                    });
                }
                chips.append(&all_btn);
                for k in keys {
                    let id = k.to_string();
                    let tb = gtk::ToggleButton::builder().child(&transit::key_badge(&k, false, 28)).active(line_filter.borrow().as_deref() == Some(id.as_str())).build();
                    let (lf, me) = (line_filter.clone(), me.clone());
                    tb.connect_clicked(move |_| {
                        let cur = lf.borrow().clone();
                        lf.replace(if cur.as_deref() == Some(id.as_str()) { None } else { Some(id.clone()) });
                        let r_now = me.borrow().clone();
                        if let Some(r) = r_now {
                            gtk::glib::idle_add_local_once(move || r());
                        }
                    });
                    chips.append(&tb);
                }
                body.append(&gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::Automatic).child(&chips).build());
            }
            match &*state {
                None => body.append(&widgets::loading()),
                Some(Err(e)) => {
                    let load = load.clone();
                    body.append(&widgets::empty_with_button("dialog-warning-symbolic", t("Couldn't load this"), Some(e), t("Retry"), move || load()));
                }
                Some(Ok(_)) => {
                    let lf = line_filter.borrow().clone();
                    let shown: Vec<&Departure> = all.iter().filter(|d| lf.as_ref().is_none_or(|x| d.line_key().is_some_and(|k| &k.to_string() == x))).collect();
                    if shown.is_empty() {
                        body.append(&widgets::empty("x-office-calendar-symbolic", t("No departures this day"), Some(t("Nothing is timetabled at this stop on this day, or for this line."))));
                        return;
                    }
                    let now = time::now();
                    let hour_now = time::local(now).hour;
                    let mut current_hour: Option<u32> = None;
                    let mut target: Option<gtk::Widget> = None;
                    for d in shown {
                        let h = time::local(d.scheduled).hour;
                        if current_hour != Some(h) {
                            current_hour = Some(h);
                            let l = gtk::Label::builder().label(format!("{h:02}:00")).xalign(0.0).css_classes(["hour-title"]).build();
                            if day_index.get() == 0 && target.is_none() && h >= hour_now {
                                target = Some(l.clone().upcast());
                            }
                            body.append(&l);
                        }
                        let open: Option<Rc<dyn Fn()>> = d.trip.as_ref().map(|_| {
                            let (w, d) = (win.clone(), d.clone().with_stop(&key.number));
                            Rc::new(move || crate::ui::trip::open_departure(&w, &d)) as Rc<dyn Fn()>
                        });
                        let info = d.line_key().and_then(|k| lines::get(&k));
                        let row = transit::departure_row(d, info.as_ref(), now, true, true, &[], open);
                        if d.scheduled < now {
                            row.add_css_class("gone");
                        }
                        body.append(&row);
                    }
                    // Today: start at the current hour rather than at five in the morning.
                    if let Some(tw) = target.filter(|_| !scrolled_once.get()) {
                        scrolled_once.set(true);
                        let sc = scroll.clone();
                        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(120), move || {
                            if let Some(p) = tw.compute_point(&sc.child().unwrap(), &gtk::graphene::Point::new(0.0, 0.0)) {
                                // (Its place is counted from what is in view.)
                                let adj = sc.vadjustment();
                                adj.set_value((adj.value() + p.y() as f64 - 8.0).max(0.0));
                            }
                        });
                    }
                }
            }
        })
    };
    render.replace(Some(r.clone()));
    // The render closure refers to itself through `render`: let go of it with the screen.
    crate::ui::release::on_close(&page, move || drop(render.take()));
    load();
    win.push(&page);
}

// ---------------------------------------------------------------- other operators

fn mode_label(m: LegMode) -> Option<&'static str> {
    Some(match m {
        LegMode::Train => t("Train"),
        LegMode::Metro => t("Metro"),
        LegMode::Tram => t("Tram"),
        LegMode::Bus => t("Bus"),
        _ => return None,
    })
}

/// Departures at a stop or station of another Belgian operator (NMBS/SNCB, STIB/MIVB, TEC…), from
/// Transitous: no key needed, and only with "Use Transitous" on.
pub fn open_other(win: &Window, stop_id: String, name: String) {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_bottom(32);
    let (page, _) = widgets::page(if name.is_empty() { t("Departures") } else { &name }, &widgets::scroll(&body));
    let state: Rc<RefCell<(Option<Vec<OtherDeparture>>, Option<String>, Option<i64>)>> = Rc::new(RefCell::new((None, None, None)));
    let render: Rc<dyn Fn()> = {
        let (body, state, win) = (body.clone(), state.clone(), win.clone());
        Rc::new(move || {
            widgets::clear(&body);
            let p = prefs::load();
            if !p.use_transitous {
                let v = widgets::empty_with_button("lijn-directions-symbolic", t("Needs Transitous"), Some(t("Departures of NMBS/SNCB, STIB/MIVB, TEC and other operators come from Transitous. Turn it on to see them; this stop's id is then sent to transitous.org.")), t("Turn on"), || {
                    prefs::update(|p| p.use_transitous = true);
                });
                body.append(&v);
                return;
            }
            let _ = &win;
            let st = state.borrow();
            match (&st.0, &st.1) {
                (None, None) => body.append(&widgets::loading()),
                (None, Some(e)) => body.append(&widgets::empty("dialog-warning-symbolic", t("Couldn't load this"), Some(e))),
                (Some(l), _) if l.is_empty() => body.append(&widgets::empty("lijn-departures-symbolic", t("No departures coming up"), Some(t("Transitous lists no departures here in the coming hours.")))),
                (Some(l), _) => {
                    let now = time::now();
                    let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
                    rows.set_margin_start(20);
                    rows.set_margin_end(20);
                    for o in l {
                        rows.append(&widgets::divider());
                        rows.append(&transit::departure_row(&o.departure, Some(o.badge.as_ref().cloned().unwrap_or_else(|| crate::data::lines::LineInfo::plain("?", None, None))).as_ref(), now, p.clock_times(), false, &[], None));
                        let details = [o.operator.clone(), mode_label(o.mode).map(str::to_string), o.track.clone().filter(|x| !x.trim().is_empty()).map(|x| f("Platform {a0}", &[("a0", &x)]))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
                        if !details.is_empty() {
                            let d = widgets::text(&details, &["dim-label", "caption"]);
                            d.set_margin_start(16);
                            d.set_margin_end(16);
                            d.set_margin_bottom(8);
                            rows.append(&d);
                        }
                    }
                    body.append(&rows);
                    let foot = gtk::Box::new(gtk::Orientation::Vertical, 4);
                    foot.set_margin_start(22);
                    foot.set_margin_end(22);
                    foot.set_margin_top(12);
                    if let Some(u) = st.2 {
                        foot.append(&transit::updated_line(u));
                    }
                    if let Some(e) = &st.1 {
                        foot.append(&widgets::text(e, &["error-text", "caption"]));
                    }
                    foot.append(&widgets::text(t("From Transitous (transitous.org), with live times where the operator publishes them: NMBS/SNCB and TEC have live data, STIB/MIVB shows timetable times only."), &["dim-label", "caption"]));
                    body.append(&foot);
                }
            }
        })
    };
    let render = widgets::gently(render);
    let load: Rc<dyn Fn()> = {
        let (state, render, page, id) = (state.clone(), render.clone(), page.clone(), stop_id.clone());
        Rc::new(move || {
            if !prefs::load().use_transitous {
                render();
                return;
            }
            let (state, render, page, id) = (state.clone(), render.clone(), page.clone(), id.clone());
            rt::spawn_local(async move {
                let r = rt::run(transitous::stop_times(id, 40)).await;
                {
                    let mut s = state.borrow_mut();
                    match r {
                        Ok((n, l)) => {
                            if let Some(n) = n {
                                page.set_title(&n);
                            }
                            s.0 = Some(l);
                            s.1 = None;
                            s.2 = Some(time::now());
                        }
                        Err(e) => s.1 = Some(crate::api::humanize(&e)),
                    }
                }
                render();
            });
        })
    };
    render();
    load();
    {
        let load = load.clone();
        widgets::every(&body, 30, move || load());
    }
    {
        let render = render.clone();
        transit::tick_now(&body, move || render());
    }
    {
        let load = load.clone();
        prefs::watch(&body, move |_| load());
    }
    win.push(&page);
}
