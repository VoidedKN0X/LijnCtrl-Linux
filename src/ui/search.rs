// SPDX-License-Identifier: GPL-3.0-only
//! The Search tab (SearchScreen.kt): stops by name (in any word order) or the number on their sign,
//! lines by number, every stop in a town, and, with Transitous on, shops, addresses, landmarks and
//! other operators' stops; every stop of a town (TownScreen.kt); the stops around a place (PlaceScreen.kt).

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::api::delijn::{self, ApiSearchLineDirection, ApiStop, LineKey, StopKey};
use crate::api::transitous::{self, PlaceKind, PlaceResult, PlanPoint};
use crate::data::{lines, prefs, saved};
use crate::i18n::{f, p, t};
use crate::repo::{self, Town};
use crate::ui::window::Window;
use crate::ui::{transit, widgets};
use crate::rt;

/// Results for one query: each part loads on its own, so one failing doesn't hide the rest.
#[derive(Default, Clone)]
struct Results {
    number_match: Option<ApiStop>,
    towns: Vec<Town>,
    lines: Vec<Vec<ApiSearchLineDirection>>,
    stops: Vec<ApiStop>,
    total_stops: usize,
    places: Vec<PlaceResult>,
    places_error: Option<String>,
    stops_error: Option<String>,
}

pub fn place_icon(kind: PlaceKind) -> &'static str {
    match kind {
        PlaceKind::Stop => "lijn-bus-symbolic",
        PlaceKind::Place => "mark-location-symbolic",
        PlaceKind::Address => "go-home-symbolic",
        PlaceKind::Street => "lijn-signpost-symbolic",
    }
}

/// A stop in a list: name, where it is, a button to plan a route there and a star to save it.
pub fn stop_result_row(win: &Window, entity: &str, number: &str, name: &str, municipality: Option<&str>, distance: Option<String>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    row.set_margin_start(20);
    row.set_margin_end(8);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    col.set_margin_top(10);
    col.set_margin_bottom(10);
    col.append(&gtk::Label::builder().label(name).xalign(0.0).wrap(true).lines(4).ellipsize(gtk::pango::EllipsizeMode::End).build());
    let sub = [distance, municipality.map(str::to_string), Some(f("Stop {a0}", &[("a0", &number)]))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    col.append(&gtk::Label::builder().label(sub).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["dim-label", "caption"]).build());
    let key = StopKey::new(entity, number);
    let open = {
        let (w, k, n) = (win.clone(), key.clone(), name.to_string());
        widgets::row_button(&col, move || crate::ui::stop::open(&w, k.clone(), Some(n.clone())))
    };
    row.append(&open);
    // Route here: the stop's position is looked up first (search results don't always carry it).
    let route = {
        let (w, k, n, m) = (win.clone(), key.clone(), name.to_string(), municipality.map(str::to_string));
        widgets::icon_button("lijn-directions-symbolic", t("Route here"), move |_| {
            let (w, k, n, m) = (w.clone(), k.clone(), n.clone(), m.clone());
            rt::spawn_local(async move {
                let k2 = k.clone();
                if let Ok(s) = rt::run(async move { delijn::stop(&k2).await }).await {
                    if let Some((a, b)) = s.point() {
                        crate::ui::plan::route_to(&w, PlanPoint::at(&n, a, b, Some(k.clone()), m.clone()));
                    }
                }
            });
        })
    };
    route.set_valign(gtk::Align::Center);
    row.append(&route);
    let star = gtk::Button::builder().css_classes(["flat"]).valign(gtk::Align::Center).build();
    let paint = {
        let (star, key) = (star.clone(), key.clone());
        move || {
            let s = saved::get().is_saved(&key);
            star.set_icon_name(if s { "starred-symbolic" } else { "non-starred-symbolic" });
            star.set_tooltip_text(Some(if s { t("Remove from Stops") } else { t("Add to Stops") }));
            if s { star.add_css_class("accent-text") } else { star.remove_css_class("accent-text") }
        }
    };
    paint();
    {
        let (key, name, m) = (key.clone(), name.to_string(), municipality.map(str::to_string));
        star.connect_clicked(move |_| saved::toggle_stop(saved::SavedStop { entity: key.entity.clone(), number: key.number.clone(), name: name.clone(), municipality: m.clone(), nickname: None }));
    }
    saved::watch(&star, paint);
    row.append(&star);
    row
}

/// Shown while address search is off: one tap turns it on, and it says plainly that what you type
/// then goes to Transitous.
pub fn address_prompt() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    b.add_css_class("prompt-card");
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    head.append(&gtk::Image::builder().icon_name("mark-location-symbolic").css_classes(["accent-icon"]).build());
    head.append(&gtk::Label::builder().label(t("Looking for an address or a place?")).xalign(0.0).wrap(true).css_classes(["heading"]).build());
    b.append(&head);
    b.append(&widgets::text(t("De Lijn can only search stops. Turn on Transitous to also find shops, landmarks and addresses (and to plan routes). What you type is then sent to transitous.org."), &["dim-label", "caption"]));
    let on = gtk::Button::builder().label(t("Turn on")).css_classes(["flat", "accent-text"]).halign(gtk::Align::Start).build();
    on.connect_clicked(|_| {
        prefs::update(|p| p.use_transitous = true);
    });
    b.append(&on);
    let c = widgets::card(&b, false);
    c.set_margin_start(20);
    c.set_margin_end(20);
    c.set_margin_top(8);
    c.set_margin_bottom(8);
    c
}

fn place_row(win: &Window, pl: &PlaceResult) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    row.set_margin_start(20);
    row.set_margin_end(8);
    let inner = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    inner.append(&gtk::Image::builder().icon_name(place_icon(pl.kind)).css_classes(["accent-icon"]).build());
    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    col.set_margin_top(6);
    col.set_margin_bottom(6);
    col.append(&gtk::Label::builder().label(&pl.name).xalign(0.0).wrap(true).lines(4).ellipsize(gtk::pango::EllipsizeMode::End).build());
    let sub = [pl.detail.clone(), if pl.kind == PlaceKind::Stop { None } else { Some(t("stops nearby").to_string()) }].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    col.append(&gtk::Label::builder().label(sub).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["dim-label", "caption"]).build());
    inner.append(&col);
    let open = {
        let (w, pl) = (win.clone(), pl.clone());
        widgets::row_button(&inner, move || {
            if let Some(s) = &pl.stop {
                crate::ui::stop::open(&w, s.clone(), Some(pl.name.clone()));
            } else if let Some(o) = &pl.other_stop_id {
                crate::ui::stop::open_other(&w, o.clone(), pl.name.clone());
            } else {
                open_place(&w, pl.lat, pl.lon, pl.name.clone(), pl.detail.clone());
            }
        })
    };
    row.append(&open);
    // Straight to the route planner, with this place as the destination.
    let (w, pl2) = (win.clone(), pl.clone());
    let route = widgets::icon_button("lijn-directions-symbolic", t("Route here"), move |_| crate::ui::plan::route_to(&w, PlanPoint::at(&pl2.name, pl2.lat, pl2.lon, pl2.stop.clone(), pl2.detail.clone())));
    route.set_valign(gtk::Align::Center);
    row.append(&route);
    row
}

fn town_row(win: &Window, town: &Town) -> gtk::Button {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    row.set_margin_start(20);
    row.set_margin_end(20);
    row.set_margin_top(10);
    row.set_margin_bottom(10);
    row.append(&gtk::Image::builder().icon_name("lijn-city-symbolic").css_classes(["accent-icon"]).build());
    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    col.append(&gtk::Label::builder().label(&town.name).xalign(0.0).build());
    let sub = match &town.part_of {
        Some(p) => f("All stops in {a0} (part of {a1})", &[("a0", &town.name), ("a1", p)]),
        None => f("All stops in {a0}", &[("a0", &town.name)]),
    };
    col.append(&gtk::Label::builder().label(sub).xalign(0.0).wrap(true).css_classes(["dim-label", "caption"]).build());
    row.append(&col);
    let (w, n, name) = (win.clone(), town.number.clone(), town.name.clone());
    widgets::row_button(&row, move || open_town(&w, n.clone(), name.clone()))
}

/// A line with its directions ("to Moscou · to Flanders Expo").
fn line_row(win: &Window, dirs: &[ApiSearchLineDirection]) -> gtk::Button {
    let first = &dirs[0];
    let key = LineKey::new(first.entity.clone(), first.line.clone());
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    row.set_margin_start(20);
    row.set_margin_end(20);
    row.set_margin_top(8);
    row.set_margin_bottom(8);
    row.append(&transit::line_badge(lines::get(&key).as_ref(), first.public_number.as_deref().unwrap_or(&first.line), false, 48));
    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    let mut ends: Vec<String> = vec![];
    for d in dirs {
        if let Some(e) = crate::ui::line::direction_end(d.description.as_deref()) {
            if !ends.contains(&e) {
                ends.push(e);
            }
        }
    }
    let title = if ends.is_empty() { first.description.clone().unwrap_or_default() } else { ends.iter().map(|e| f("to {a0}", &[("a0", e)])).collect::<Vec<_>>().join("  ·  ") };
    col.append(&gtk::Label::builder().label(title).xalign(0.0).wrap(true).lines(4).ellipsize(gtk::pango::EllipsizeMode::End).build());
    if let Some(d) = &first.description {
        col.append(&gtk::Label::builder().label(d).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["dim-label", "caption"]).build());
    }
    row.append(&col);
    let w = win.clone();
    widgets::row_button(&row, move || crate::ui::line::open(&w, key.clone(), None))
}

pub fn tab(win: &Window) -> gtk::Widget {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let head = crate::ui::home::tab_header(win, t("Search"), None);
    // (Otherwise nothing of what is found is left below the field.)
    crate::ui::room::only_with(win.widget(), &head);
    root.append(&head);
    let entry = gtk::SearchEntry::builder().placeholder_text(t("Stop, line or town")).margin_start(20).margin_end(20).build();
    crate::ui::hint::fits(&entry);
    root.append(&entry);
    let progress = gtk::ProgressBar::builder().css_classes(["osd"]).margin_start(20).margin_end(20).margin_top(8).visible(false).build();
    root.append(&progress);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_top(4);
    body.set_margin_bottom(24 + widgets::BOTTOM_CLEARANCE);
    root.append(&widgets::scroll(&body));

    let results: Rc<RefCell<Option<Results>>> = Rc::new(RefCell::new(None));
    let query = Rc::new(RefCell::new(String::new()));
    let generation = Rc::new(Cell::new(0u64));
    let loading_more = Rc::new(Cell::new(false));
    let render: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let r: Rc<dyn Fn()> = {
        let (win, body, results, query, loading_more, render) = (win.clone(), body.clone(), results.clone(), query.clone(), loading_more.clone(), render.clone());
        Rc::new(move || {
            widgets::clear(&body);
            let q = query.borrow().trim().to_string();
            let transitous_on = prefs::load().use_transitous;
            let Some(r) = results.borrow().clone() else {
                body.append(&widgets::empty("lijn-signpost-symbolic", t("Find a stop"), Some(t("Type a stop's name (\"Gent Korenmarkt\"), the number on its sign, a line number (\"T1\", \"71\") or a town to list all its stops."))));
                return;
            };
            let nothing = r.number_match.is_none() && r.towns.is_empty() && r.lines.is_empty() && r.stops.is_empty() && r.places.is_empty() && r.places_error.is_none();
            if nothing {
                // Nothing among the stops: often an address or a shop, which address search can find.
                if !transitous_on && q.chars().count() >= 3 {
                    body.append(&address_prompt());
                }
                match &r.stops_error {
                    Some(e) => body.append(&widgets::empty("edit-find-symbolic", t("Search failed"), Some(e))),
                    None => body.append(&widgets::empty("edit-find-symbolic", t("Nothing found"), Some(t("Try fewer or different words.")))),
                }
                return;
            }
            if let Some(s) = &r.number_match {
                body.append(&widgets::section_title(t("Stop with this number")));
                body.append(&stop_result_row(&win, &s.entity, &s.number, s.name.as_deref().unwrap_or(&s.number), s.municipality.as_deref(), None));
            }
            if let Some(e) = &r.places_error {
                body.append(&widgets::section_title(t("Places and addresses")));
                let l = widgets::text(&f("Couldn't search places and addresses: {a0}", &[("a0", e)]), &["error-text", "caption"]);
                l.set_margin_start(20);
                l.set_margin_end(20);
                body.append(&l);
            }
            if !r.places.is_empty() {
                body.append(&widgets::section_title(t("Places and addresses")));
                for pl in &r.places {
                    body.append(&place_row(&win, pl));
                }
            }
            if !transitous_on && q.chars().count() >= 3 {
                body.append(&address_prompt());
            }
            if !r.towns.is_empty() {
                body.append(&widgets::section_title(t("Towns")));
                for town in &r.towns {
                    body.append(&town_row(&win, town));
                }
            }
            if !r.lines.is_empty() {
                body.append(&widgets::section_title(t("Lines")));
                for dirs in &r.lines {
                    body.append(&line_row(&win, dirs));
                }
            }
            if !r.stops.is_empty() || r.stops_error.is_some() {
                body.append(&widgets::section_title(t("Stops")));
            }
            if let (Some(e), true) = (&r.stops_error, r.stops.is_empty()) {
                let l = widgets::text(e, &["error-text", "caption"]);
                l.set_margin_start(20);
                body.append(&l);
            }
            for s in &r.stops {
                body.append(&stop_result_row(&win, &s.entity, &s.number, s.name.as_deref().unwrap_or(&s.number), s.municipality.as_deref(), None));
            }
            if r.total_stops > r.stops.len() {
                let more = gtk::Button::builder().label(if loading_more.get() { t("Loading…").to_string() } else { f("Show more ({a0} of {a1})", &[("a0", &r.stops.len()), ("a1", &r.total_stops)]) }).css_classes(["flat"]).sensitive(!loading_more.get()).margin_start(20).margin_end(20).build();
                let (results, query, loading_more, render) = (results.clone(), query.clone(), loading_more.clone(), render.clone());
                more.connect_clicked(move |_| {
                    if loading_more.replace(true) {
                        return;
                    }
                    let f_now = render.borrow().clone();
                    if let Some(f) = f_now {
                        f();
                    }
                    let (results, query, loading_more, render) = (results.clone(), query.clone(), loading_more.clone(), render.clone());
                    let start = results.borrow().as_ref().map(|r| r.stops.len()).unwrap_or(0);
                    let q = query.borrow().trim().to_string();
                    rt::spawn_local(async move {
                        if let Ok(more) = rt::run(async move { delijn::search_stops(&q, repo::SEARCH_PAGE, start, None).await }).await {
                            if let Some(r) = results.borrow_mut().as_mut() {
                                let mut seen: HashSet<StopKey> = r.stops.iter().map(|s| s.key()).collect();
                                r.stops.extend(more.stops.iter().filter(|s| seen.insert(s.key())).cloned());
                                r.total_stops = more.total();
                            }
                        }
                        loading_more.set(false);
                        let f_now = render.borrow().clone();
                        if let Some(f) = f_now {
                            f();
                        }
                    });
                });
                body.append(&more);
            }
        })
    };
    render.replace(Some(r.clone()));
    let search: Rc<dyn Fn()> = {
        let (results, query, generation, r, progress) = (results.clone(), query.clone(), generation.clone(), r.clone(), progress.clone());
        Rc::new(move || {
            let q = query.borrow().trim().to_string();
            let g = generation.get() + 1;
            generation.set(g);
            if q.is_empty() || (q.chars().count() < 2 && !q.chars().all(|c| c.is_ascii_digit())) {
                results.replace(None);
                progress.set_visible(false);
                r();
                return;
            }
            let (results, generation, r, progress) = (results.clone(), generation.clone(), r.clone(), progress.clone());
            // Waits until you stop typing for a moment, so every keystroke isn't a request.
            glib::timeout_add_local_once(std::time::Duration::from_millis(350), move || {
                if generation.get() != g {
                    return;
                }
                progress.set_visible(true);
                let pulse = {
                    let progress = progress.clone();
                    glib::timeout_add_local(std::time::Duration::from_millis(120), move || {
                        progress.pulse();
                        glib::ControlFlow::Continue
                    })
                };
                let use_transitous = prefs::load().use_transitous;
                rt::spawn_local(async move {
                    let res = rt::run(async move {
                        let digits = q.chars().all(|c| c.is_ascii_digit());
                        let letters = q.chars().any(|c| c.is_alphabetic());
                        let number = async { if digits && (5..=6).contains(&q.len()) { repo::find_by_number(q.clone()).await } else { None } };
                        let towns = async { if letters { repo::towns_matching(q.clone(), 4).await } else { vec![] } };
                        let line_dirs = async {
                            let found = delijn::search_lines(&q, 30).await.unwrap_or_default();
                            lines::remember(&found);
                            found
                        };
                        let stops = repo::search_stops_any_order(q.clone());
                        let places = async {
                            if use_transitous && q.chars().count() >= 3 && letters { transitous::geocode(q.clone(), 6).await } else { Ok(vec![]) }
                        };
                        let (number, towns, line_dirs, stops, places) = futures_util::join!(number, towns, line_dirs, stops, places);
                        let mut grouped: Vec<Vec<ApiSearchLineDirection>> = vec![];
                        for d in line_dirs {
                            match grouped.iter_mut().find(|g| g[0].entity == d.entity && g[0].line == d.line) {
                                Some(g) => g.push(d),
                                None => grouped.push(vec![d]),
                            }
                        }
                        grouped.truncate(8);
                        lines::ensure(grouped.iter().map(|g| LineKey::new(g[0].entity.clone(), g[0].line.clone())).collect()).await;
                        let stop_list = stops.as_ref().map(|s| s.stops.clone()).unwrap_or_default();
                        Results {
                            number_match: number,
                            towns,
                            lines: grouped,
                            total_stops: stops.as_ref().map(|s| s.total()).unwrap_or(0),
                            stops_error: stops.as_ref().err().map(crate::api::humanize),
                            // De Lijn stops the stop search already listed aren't repeated as places.
                            places: places.as_ref().map(|l| l.iter().filter(|p| p.stop.as_ref().is_none_or(|k| !stop_list.iter().any(|s| s.number == k.number))).cloned().collect()).unwrap_or_default(),
                            places_error: places.as_ref().err().map(crate::api::humanize),
                            stops: stop_list,
                        }
                    })
                    .await;
                    pulse.remove();
                    if generation.get() != g {
                        return;
                    }
                    progress.set_visible(false);
                    results.replace(Some(res));
                    r();
                });
            });
        })
    };
    {
        let (query, search) = (query.clone(), search.clone());
        entry.connect_search_changed(move |e| {
            let t: String = e.text().chars().take(80).collect();
            query.replace(t);
            search();
        });
    }
    {
        let search = search.clone();
        prefs::watch(&root, move |_| search());
    }
    r();
    // For tests on a device: LIJNCTRL_SEARCH=gent types a search.
    if let Ok(q) = crate::hook!("LIJNCTRL_SEARCH") {
        entry.set_text(&q);
    }
    root.upcast()
}

/// Every De Lijn stop in one town or village, A to Z, with a filter.
pub fn open_town(win: &Window, number: String, name: String) {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_bottom(32);
    let (page, _) = widgets::page(&name, &widgets::scroll(&body));
    body.append(&widgets::loading());
    let w = win.clone();
    rt::spawn_local(async move {
        let n = number.clone();
        let r = rt::run(async move {
            let mut l = delijn::municipality_stops(&n).await?;
            let mut seen = HashSet::new();
            l.retain(|s| seen.insert(s.key()));
            l.sort_by_key(|s| (repo::fold(s.name.as_deref().unwrap_or(&s.number)), s.number.clone()));
            anyhow::Ok(l)
        })
        .await;
        widgets::clear(&body);
        match r {
            Err(e) => {
                let (w2, n2, name2) = (w.clone(), number.clone(), name.clone());
                body.append(&widgets::empty_with_button("dialog-warning-symbolic", t("Couldn't load this"), Some(&crate::api::humanize(&e)), t("Retry"), move || {
                    w2.pop();
                    open_town(&w2, n2.clone(), name2.clone());
                }));
            }
            Ok(all) => {
                let filter = gtk::SearchEntry::builder().placeholder_text(t("Filter stops")).margin_start(20).margin_end(20).margin_top(4).build();
                crate::ui::hint::fits(&filter);
                body.append(&filter);
                let count = widgets::text(&p("{n} stop", "{n} stops", all.len() as i64, &[]), &["dim-label", "caption"]);
                count.set_margin_start(22);
                count.set_margin_top(6);
                count.set_margin_bottom(4);
                body.append(&count);
                let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
                body.append(&list);
                let fill = {
                    let (list, all, w) = (list.clone(), all.clone(), w.clone());
                    move |q: &str| {
                        widgets::clear(&list);
                        let fq = repo::fold(q.trim());
                        let shown: Vec<&ApiStop> = all.iter().filter(|s| fq.is_empty() || repo::fold(s.name.as_deref().unwrap_or("")).contains(&fq) || s.number.starts_with(&fq)).collect();
                        if shown.is_empty() {
                            list.append(&widgets::empty("edit-find-symbolic", t("Nothing found"), Some(t("Try fewer or different words."))));
                        }
                        for s in shown {
                            list.append(&stop_result_row(&w, &s.entity, &s.number, s.name.as_deref().unwrap_or(&s.number), s.municipality.as_deref(), None));
                        }
                    }
                };
                fill("");
                filter.connect_search_changed(move |e| fill(&e.text().chars().take(60).collect::<String>()));
            }
        }
    });
    win.push(&page);
}

/// A place from the search (an address, a shop, a landmark) and the De Lijn stops around it, closest
/// first: how "Vandenborre Roeselare" gets you to the right stop.
pub fn open_place(win: &Window, lat: f64, lon: f64, name: String, detail: Option<String>) {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_bottom(32);
    let (page, header) = widgets::page(&name, &widgets::scroll(&body));
    {
        let (w, n, d) = (win.clone(), name.clone(), detail.clone());
        header.pack_end(&widgets::icon_button("lijn-directions-symbolic", t("Route here"), move |_| crate::ui::plan::route_to(&w, PlanPoint::at(&n, lat, lon, None, d.clone()))));
    }
    body.append(&widgets::loading());
    let w = win.clone();
    rt::spawn_local(async move {
        let r = rt::run(repo::stops_near_place(lat, lon)).await;
        widgets::clear(&body);
        if let Some(d) = detail.as_ref().filter(|d| !d.trim().is_empty()) {
            let l = widgets::text(d, &["dim-label"]);
            l.set_margin_start(20);
            l.set_margin_end(20);
            l.set_margin_top(4);
            body.append(&l);
        }
        match r {
            Err(e) => {
                let (w2, n2, d2) = (w.clone(), name.clone(), detail.clone());
                body.append(&widgets::empty_with_button("dialog-warning-symbolic", t("Couldn't load this"), Some(&crate::api::humanize(&e)), t("Retry"), move || {
                    w2.pop();
                    open_place(&w2, lat, lon, n2.clone(), d2.clone());
                }));
            }
            Ok(stops) if stops.is_empty() => body.append(&widgets::empty("location-services-disabled-symbolic", t("No stops near this place"), Some(t("There are no De Lijn stops within 2 km of this place.")))),
            Ok(stops) => {
                body.append(&widgets::section_title(t("Stops nearby, closest first")));
                for s in &stops {
                    body.append(&stop_result_row(&w, &s.entity(), &s.id, s.name.as_deref().unwrap_or(&s.id), None, s.metres().map(|m| f("{a0} m", &[("a0", &m)]))));
                }
                let l = widgets::text(t("Places and addresses come from De Lijn's own search, the same as in its app."), &["dim-label", "caption"]);
                l.set_margin_start(20);
                l.set_margin_end(20);
                l.set_margin_top(12);
                body.append(&l);
            }
        }
    });
    win.push(&page);
}
