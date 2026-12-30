// SPDX-License-Identifier: GPL-3.0-only
//! The Stops tab (StopsScreen.kt): your saved stops, each with its next departures, live, refreshing
//! every 30 seconds while it's on screen; and your saved lines as badges above them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;

use crate::api::delijn::{self, StopKey};
use crate::api::departures::{self, Departure, Disruption};
use crate::data::{lines, prefs, saved};
use crate::i18n::{f, t};
use crate::ui::{transit, widgets};
use crate::ui::window::Window;
use crate::{repo, rt, time};

/// Departures shown per stop.
const PER_STOP: usize = 3;
pub const REFRESH_S: u32 = 30;

#[derive(Default)]
struct State {
    departures: HashMap<StopKey, Vec<Departure>>,
    errors: HashMap<StopKey, String>,
    affecting: HashMap<String, Vec<Disruption>>,
    updated: Option<i64>,
    loading: bool,
}

/// Loads the departures of every saved stop: in batches of 10, topped up with the timetable, with the
/// disruptions that affect what's shown.
async fn load(stops: Vec<StopKey>, filters: HashMap<String, Vec<String>>, language: String) -> (HashMap<StopKey, Vec<Departure>>, HashMap<StopKey, String>, HashMap<String, Vec<Disruption>>) {
    let mut result: HashMap<StopKey, Vec<Departure>> = HashMap::new();
    let mut failed: HashMap<StopKey, String> = HashMap::new();
    let groups = stops.chunks(10).map(|g| g.to_vec()).map(|group| async move {
        match delijn::realtime_many(&group, PER_STOP + 2).await {
            Ok(batch) => {
                let by_number: HashMap<String, Vec<Departure>> = batch.iter().flat_map(departures::by_stop).collect();
                group.into_iter().map(|k| {
                    let l = by_number.get(&k.number).cloned().unwrap_or_default();
                    (k, Ok(l))
                }).collect::<Vec<_>>()
            }
            Err(_) => {
                let mut out = vec![];
                for k in group {
                    let r = delijn::realtime(&k, PER_STOP + 2).await.map(|s| departures::at_stop(&s, &k.number));
                    out.push((k, r));
                }
                out
            }
        }
    });
    for (k, r) in futures_util::future::join_all(groups).await.into_iter().flatten() {
        match r {
            Ok(l) => {
                result.insert(k, l);
            }
            Err(e) => {
                failed.insert(k, crate::api::humanize(&e));
            }
        }
    }
    // Topped up with the timetable, so stops without live data aren't empty. Stops with a line filter
    // look further ahead, so there's still a handful left after filtering.
    let merged = futures_util::future::join_all(stops.iter().map(|k| {
        let live = result.get(k).cloned().unwrap_or_default();
        let filter = filters.get(&k.to_string()).cloned().unwrap_or_default();
        async move {
            let m = if filter.is_empty() {
                repo::top_up(k, live, PER_STOP).await
            } else {
                let mut l: Vec<Departure> = repo::top_up(k, live, 30).await.into_iter().filter(|d| d.line_key().is_some_and(|x| filter.contains(&x.to_string()))).collect();
                l.truncate(PER_STOP);
                l
            };
            (k.clone(), m)
        }
    }))
    .await;
    for (k, m) in merged {
        if !m.is_empty() || result.contains_key(&k) {
            if !m.is_empty() {
                failed.remove(&k);
            }
            result.insert(k, m);
        }
    }
    let all_lines: Vec<_> = result.values().flatten().filter_map(|d| d.line_key()).collect();
    lines::ensure(all_lines).await;
    let affecting = futures_util::future::join_all(result.iter().map(|(k, l)| {
        let (k, l, language) = (k.clone(), l.iter().take(PER_STOP).cloned().collect::<Vec<_>>(), language.clone());
        async move { repo::for_departures(k, l, language, true).await }
    }))
    .await
    .into_iter()
    .flatten()
    .collect();
    (result, failed, affecting)
}

pub fn tab(win: &Window) -> gtk::Widget {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let refresh = widgets::square_button("view-refresh-symbolic", t("Refresh"), |_| {});
    root.append(&crate::ui::home::tab_header(win, t("Stops"), Some(refresh.upcast_ref())));
    let lines_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    lines_row.set_margin_start(20);
    lines_row.set_margin_end(20);
    lines_row.set_margin_bottom(8);
    let lines_scroll = gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::Automatic).child(&lines_row).build();
    root.append(&lines_scroll);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 28);
    body.set_margin_start(20);
    body.set_margin_end(20);
    body.set_margin_top(4);
    body.set_margin_bottom(24 + widgets::BOTTOM_CLEARANCE);
    let stack = gtk::Stack::new();
    stack.add_named(&widgets::scroll(&body), Some("list"));
    let empty = widgets::empty("non-starred-symbolic", t("No saved stops yet"), Some(t("Find a stop with Search or Nearby and tap its star. Your saved stops show up here with their next departures, live.")));
    empty.set_margin_bottom(widgets::BOTTOM_CLEARANCE);
    stack.add_named(&empty, Some("empty"));
    stack.set_vexpand(true);
    root.append(&stack);

    let state = Rc::new(RefCell::new(State::default()));
    let draw: Rc<dyn Fn()> = {
        let (win, state, body, stack, lines_row, lines_scroll) = (win.clone(), state.clone(), body.clone(), stack.clone(), lines_row.clone(), lines_scroll.clone());
        Rc::new(move || {
            let d = saved::get();
            // Saved lines, as badges that open the line's page.
            widgets::clear(&lines_row);
            lines_scroll.set_visible(!d.lines.is_empty());
            for l in &d.lines {
                let info = lines::get(&l.key());
                let badge = transit::line_badge(info.as_ref(), &l.public_number, true, 44);
                let (w, k) = (win.clone(), l.key());
                let b = gtk::Button::builder().child(&badge).css_classes(["flat"]).build();
                b.connect_clicked(move |_| crate::ui::line::open(&w, k.clone(), None));
                lines_row.append(&b);
            }
            stack.set_visible_child_name(if d.stops.is_empty() { "empty" } else { "list" });
            widgets::clear(&body);
            let st = state.borrow();
            let p = prefs::load();
            let now = time::now();
            let count = d.stops.len();
            for (index, s) in d.stops.iter().enumerate() {
                body.append(&stop_card(&win, s, index, count, st.departures.get(&s.key()), st.errors.get(&s.key()), &st.affecting, now, p.clock_times()));
            }
            if let Some(u) = st.updated {
                let l = transit::updated_line(u);
                l.set_margin_start(4);
                body.append(&l);
            }
        })
    };
    let render = widgets::gently(draw);
    let reload: Rc<dyn Fn()> = {
        let (state, render) = (state.clone(), render.clone());
        Rc::new(move || {
            let d = saved::get();
            if d.stops.is_empty() || state.borrow().loading {
                render();
                return;
            }
            state.borrow_mut().loading = true;
            let stops: Vec<StopKey> = d.stops.iter().map(|s| s.key()).collect();
            let filters: HashMap<String, Vec<String>> = d.filters.clone().into_iter().collect();
            let language = prefs::load().message_language_key().to_string();
            let (state, render) = (state.clone(), render.clone());
            rt::spawn_local(async move {
                let (deps, errs, aff) = rt::run(load(stops, filters, language)).await;
                {
                    let mut s = state.borrow_mut();
                    s.departures = deps;
                    s.errors = errs;
                    s.affecting = aff;
                    s.updated = Some(time::now());
                    s.loading = false;
                }
                render();
            });
        })
    };
    render();
    reload();
    {
        let reload = reload.clone();
        refresh.connect_clicked(move |_| reload());
    }
    {
        let reload = reload.clone();
        widgets::every(&root, REFRESH_S, move || reload());
    }
    {
        let render = render.clone();
        transit::tick_now(&root, move || render());
    }
    {
        let (reload, render) = (reload.clone(), render.clone());
        let last: Rc<RefCell<(Vec<StopKey>, Vec<(String, Vec<String>)>)>> = Rc::new(RefCell::new(Default::default()));
        saved::watch(&root, move || {
            let d = saved::get();
            let keys: Vec<StopKey> = d.stops.iter().map(|s| s.key()).collect();
            let filters: Vec<(String, Vec<String>)> = d.filters.clone().into_iter().collect();
            let changed = {
                let l = last.borrow();
                let mut a = l.0.clone();
                let mut b = keys.clone();
                a.sort();
                b.sort();
                a != b || l.1 != filters
            };
            last.replace((keys, filters));
            if changed {
                crate::repo::forget_unsaved_timetables();
                reload();
            } else {
                render();
            }
        });
    }
    {
        let render = render.clone();
        prefs::watch(&root, move |_| render());
    }
    root.upcast()
}

#[allow(clippy::too_many_arguments)]
fn stop_card(win: &Window, s: &saved::SavedStop, index: usize, count: usize, departures: Option<&Vec<Departure>>, error: Option<&String>, affecting: &HashMap<String, Vec<Disruption>>, now: i64, clock: bool) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 14);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let names = gtk::Box::new(gtk::Orientation::Vertical, 6);
    names.set_hexpand(true);
    let label = [Some(f("Stop {a0}", &[("a0", &s.number)])), s.nickname.as_ref().map(|_| s.name.clone()), s.municipality.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    names.append(&widgets::label(&label));
    names.append(&gtk::Label::builder().label(s.title()).xalign(0.0).wrap(true).lines(4).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["stop-title"]).build());
    let open = {
        let (w, k, title) = (win.clone(), s.key(), s.title());
        widgets::row_button(&names, move || crate::ui::stop::open(&w, k.clone(), Some(title.clone())))
    };
    head.append(&open);
    let key = s.key();
    let mut items: Vec<(String, bool, Rc<dyn Fn()>)> = vec![];
    {
        let (w, s2) = (win.clone(), s.clone());
        items.push((t("Rename").into(), false, Rc::new(move || rename(&w, &s2))));
    }
    if index > 0 {
        let k = key.clone();
        items.push((t("Move up").into(), false, Rc::new(move || saved::move_stop(&k, -1))));
    }
    if index + 1 < count {
        let k = key.clone();
        items.push((t("Move down").into(), false, Rc::new(move || saved::move_stop(&k, 1))));
    }
    {
        let k = key.clone();
        items.push((t("Remove from Stops").into(), true, Rc::new(move || saved::remove_stop(&k))));
    }
    head.append(&widgets::menu_button(items));
    card.append(&head);
    let trip_open = |d: &Departure| -> Option<Rc<dyn Fn()>> {
        d.trip.as_ref()?;
        let (w, d) = (win.clone(), d.clone().with_stop(&s.number));
        Some(Rc::new(move || crate::ui::trip::open_departure(&w, &d)))
    };
    match (departures, error) {
        (None, None) => card.append(&widgets::text(t("Loading departures…"), &["dim-label", "caption"])),
        (None, Some(e)) => card.append(&widgets::text(e, &["error-text", "caption"])),
        (Some(l), _) if l.is_empty() => card.append(&widgets::text(t("No departures coming up"), &["dim-label", "caption"])),
        (Some(l), _) => {
            let first = &l[0];
            let info = first.line_key().and_then(|k| lines::get(&k));
            // The next one is the hero: the Pulse ring for your first stop, a card for the others.
            card.append(&transit::next_hero(first, info.as_ref(), now, clock, index == 0, affecting.get(&first.match_key()).map(|v| v.as_slice()).unwrap_or(&[]), trip_open(first)));
            if l.len() > 1 {
                let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
                for d in l.iter().take(PER_STOP).skip(1) {
                    rows.append(&widgets::divider());
                    let info = d.line_key().and_then(|k| lines::get(&k));
                    rows.append(&transit::departure_row(d, info.as_ref(), now, clock, true, affecting.get(&d.match_key()).map(|v| v.as_slice()).unwrap_or(&[]), trip_open(d)));
                }
                card.append(&rows);
            }
        }
    }
    card
}

/// "Rename stop": your own name for it, like Home or Work; empty uses the stop's name.
fn rename(win: &Window, s: &saved::SavedStop) {
    let k = s.key();
    widgets::prompt(
        win,
        t("Rename stop"),
        Some(&f("Your own name for {a0}, like Home or Work. Leave it empty to use the stop's name.", &[("a0", &s.name)])),
        s.nickname.as_deref().unwrap_or(""),
        t("Name"),
        t("Save"),
        gtk::InputPurpose::FreeForm,
        move |text| saved::rename_stop(&k, &text.chars().take(40).collect::<String>()),
    );
}
