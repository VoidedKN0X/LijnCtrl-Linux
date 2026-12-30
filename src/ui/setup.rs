// SPDX-License-Identifier: GPL-3.0-only
//! The API key (ApiKeyScreen.kt): asked for at first start (with Transitous and the optional GTFS
//! Realtime key), when the saved key can't be read any more, and from the You page; checked against
//! both De Lijn APIs before it's saved. The GTFS Realtime key (GtfsKeyScreen.kt). And the screen for a
//! saved file that can't be opened (AppRoot.kt UnreadableSaved).

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::api::{delijn, gtfs, ApiError};
use crate::data::{apikey, prefs, saved};
use crate::i18n::{f, t};
use crate::ui::window::Window;
use crate::ui::widgets;
use crate::rt;

const PORTAL_URL: &str = "https://data.delijn.be/";

fn step(n: usize, text: &str) -> gtk::Box {
    let r = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let b = gtk::Label::builder().label(n.to_string()).css_classes(["step-badge"]).valign(gtk::Align::Start).build();
    r.append(&b);
    let l = widgets::text(text, &[]);
    l.set_hexpand(true);
    r.append(&l);
    r
}

fn key_entry(title: &str) -> adw::PasswordEntryRow {
    let e = adw::PasswordEntryRow::builder().title(title).build();
    crate::ui::hint::fits(&e);
    e
}

/// Checks a key against both APIs: departures (core) and stop search (search).
async fn check_key(k: String) -> Result<(), String> {
    let (core, search) = futures_util::join!(delijn::entities(k.clone()), delijn::search_stops("Gent", 1, 0, Some(k)));
    let code = |e: &anyhow::Error| e.downcast_ref::<ApiError>().map(|a| a.code);
    match (core, search) {
        (Ok(_), Ok(_)) => Ok(()),
        (Err(a), Err(b)) if code(&a) == Some(401) && code(&b) == Some(401) => Err(t("De Lijn doesn't accept this key. Check that you copied the whole primary key and that your subscription to the Open Data product is active.").into()),
        (Err(a), Ok(_)) => Err(f("This key works for stop search but not for departures ({a0}). Check that your subscription covers the Core API.", &[("a0", &crate::api::humanize(&a))])),
        (Ok(_), Err(b)) => Err(f("This key works for departures but not for stop search ({a0}). Check that your subscription covers the Search API.", &[("a0", &crate::api::humanize(&b))])),
        (Err(a), Err(_)) => Err(crate::api::humanize(&a)),
    }
}

/// The key form. `first_run` adds Transitous and the GTFS key; `done` runs after saving.
fn key_form(win: &Window, first_run: bool, unreadable: bool, done: Rc<dyn Fn()>) -> gtk::Widget {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.set_margin_start(20);
    col.set_margin_end(20);
    col.set_margin_top(if first_run { 32 } else { 8 });
    col.set_margin_bottom(24);
    let icon = gtk::Image::builder().icon_name("lijn-bus-symbolic").pixel_size(34).css_classes(["icon-tile"]).halign(gtk::Align::Center).build();
    icon.set_size_request(72, 72);
    col.append(&icon);
    col.append(&gtk::Label::builder().label("LijnCtrl").css_classes(["ctrl-wordmark"]).margin_top(20).build());
    col.append(&gtk::Label::builder().label(if first_run { t("Welcome to LijnCtrl") } else { t("Change API key") }).css_classes(["title-1"]).wrap(true).justify(gtk::Justification::Center).margin_top(10).build());
    let intro = widgets::text(if unreadable { t("Your saved API key can't be read any more (this happens after the phone's secure storage is reset). Paste it again to carry on. Your saved stops are still here.") } else { t("LijnCtrl gets departures straight from De Lijn's open data. For that you need your own free API key, which takes a couple of minutes to get.") }, &["dim-label"]);
    intro.set_justify(gtk::Justification::Center);
    intro.set_xalign(0.5);
    intro.set_margin_top(8);
    intro.set_margin_bottom(24);
    col.append(&intro);
    // Whether to use Transitous, once that switch was touched.
    let transitous_chosen: Rc<Cell<Option<bool>>> = Rc::default();
    if first_run {
        let c = crate::ui::keysfile::first_start_card(win, transitous_chosen.clone());
        c.set_margin_bottom(16);
        col.append(&c);
    }
    let steps = gtk::Box::new(gtk::Orientation::Vertical, 12);
    steps.set_margin_start(20);
    steps.set_margin_end(20);
    steps.set_margin_top(18);
    steps.set_margin_bottom(18);
    steps.append(&gtk::Label::builder().label(t("How to get a key")).xalign(0.0).wrap(true).css_classes(["title-4"]).build());
    steps.append(&step(1, t("Make a free account on De Lijn's developer portal, data.delijn.be.")));
    steps.append(&step(2, t("Under Products, subscribe to the free Open Data product. One key covers both De Lijn APIs that LijnCtrl uses (departures and stop search).")));
    steps.append(&step(3, t("Open your profile on the portal, copy the primary key, and paste it below.")));
    let w = win.clone();
    let portal = widgets::secondary(t("Open data.delijn.be"), Some("adw-external-link-symbolic"), move |_| widgets::open_url(&w, PORTAL_URL));
    portal.set_halign(gtk::Align::Start);
    widgets::wrapping(&portal);
    steps.append(&portal);
    col.append(&widgets::card(&steps, false));
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).margin_top(20).build();
    let key = key_entry(t("API key"));
    list.append(&key);
    col.append(&list);
    let note = widgets::text(t("Checked with De Lijn, then stored encrypted on this phone"), &["dim-label", "caption"]);
    note.set_margin_start(12);
    note.set_margin_top(6);
    col.append(&note);
    let use_transitous = gtk::Switch::builder().active(true).valign(gtk::Align::Center).build();
    use_transitous.connect_active_notify(move |s| transitous_chosen.set(Some(s.is_active())));
    let gtfs_entry = key_entry(t("GTFS Realtime key (optional)"));
    let gtfs_note = widgets::text("", &["error-text", "caption"]);
    gtfs_note.set_visible(false);
    if first_run {
        let opt = gtk::Box::new(gtk::Orientation::Vertical, 10);
        opt.set_margin_start(20);
        opt.set_margin_end(20);
        opt.set_margin_top(18);
        opt.set_margin_bottom(18);
        opt.append(&gtk::Label::builder().label(t("Optional")).xalign(0.0).css_classes(["title-4"]).build());
        let tr = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let tc = gtk::Box::new(gtk::Orientation::Vertical, 2);
        tc.set_hexpand(true);
        tc.append(&gtk::Label::builder().label(t("Use Transitous")).xalign(0.0).wrap(true).build());
        tc.append(&widgets::text(t("Plan routes (trains included, with live delays) and find addresses and places. Where you plan to and what you search for is sent to transitous.org. Change this any time in Settings."), &["dim-label", "caption"]));
        tr.append(&tc);
        tr.append(&use_transitous);
        opt.append(&tr);
        opt.append(&gtk::Label::builder().label(t("Live buses and trams")).xalign(0.0).wrap(true).margin_top(6).build());
        opt.append(&widgets::text(t("To see where your bus or tram is right now, subscribe to De Lijn's free GTFS Realtime product on the same portal and paste its key here. You can also add it later in Settings."), &["dim-label", "caption"]));
        let gl = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
        gl.append(&gtfs_entry);
        opt.append(&gl);
        opt.append(&gtfs_note);
        let c = widgets::card(&opt, false);
        c.set_margin_top(16);
        col.append(&c);
    }
    let error = widgets::text("", &["error-text"]);
    error.set_visible(false);
    error.set_margin_top(10);
    col.append(&error);
    let spinner = adw::Spinner::builder().halign(gtk::Align::Center).visible(false).margin_top(16).build();
    let save = widgets::cta(t("Check and save"), None, |_| {});
    save.set_margin_top(16);
    save.set_sensitive(false);
    // (In large text its words made the whole page wider than the screen.)
    widgets::wrapping(&save);
    col.append(&save);
    col.append(&spinner);
    let privacy = widgets::text(t("Your key is only ever sent to api.delijn.be, over an encrypted connection. LijnCtrl has no servers of its own and collects nothing."), &["dim-label", "caption"]);
    privacy.set_justify(gtk::Justification::Center);
    privacy.set_xalign(0.5);
    privacy.set_margin_top(24);
    col.append(&privacy);
    {
        let (save, error) = (save.clone(), error.clone());
        key.connect_changed(move |e| {
            save.set_sensitive(!e.text().trim().is_empty());
            error.set_visible(false);
        });
    }
    let check: Rc<dyn Fn()> = {
        let (key, save, error, spinner, gtfs_entry, gtfs_note, use_transitous) = (key.clone(), save.clone(), error.clone(), spinner.clone(), gtfs_entry.clone(), gtfs_note.clone(), use_transitous.clone());
        Rc::new(move || {
            let k = key.text().trim().to_string();
            if k.is_empty() || !save.is_sensitive() {
                return;
            }
            save.set_sensitive(false);
            save.set_label(t("Checking with De Lijn…"));
            spinner.set_visible(true);
            error.set_visible(false);
            gtfs_note.set_visible(false);
            let g = gtfs_entry.text().trim().to_string();
            let (key, save, error, spinner, gtfs_note, use_transitous, done) = (key.clone(), save.clone(), error.clone(), spinner.clone(), gtfs_note.clone(), use_transitous.clone(), done.clone());
            rt::spawn_local(async move {
                let k2 = k.clone();
                let r = rt::run(async move { check_key(k2).await }).await;
                let reset = |save: &gtk::Button, spinner: &adw::Spinner| {
                    save.set_sensitive(true);
                    save.set_label(t("Check and save"));
                    spinner.set_visible(false);
                };
                if let Err(e) = r {
                    error.set_label(&e);
                    error.set_visible(true);
                    reset(&save, &spinner);
                    return;
                }
                if first_run && !g.is_empty() {
                    let g2 = g.clone();
                    if let Err(e) = rt::run(async move { gtfs::check(g2).await }).await {
                        gtfs_note.set_label(&crate::api::humanize(&e));
                        gtfs_note.set_visible(true);
                        reset(&save, &spinner);
                        return;
                    }
                    if let Err(e) = apikey::set(apikey::Which::Gtfs, &g) {
                        error.set_label(&crate::api::humanize(&e));
                        error.set_visible(true);
                        reset(&save, &spinner);
                        return;
                    }
                }
                if first_run {
                    let on = use_transitous.is_active();
                    prefs::update(|p| p.use_transitous = on);
                }
                if let Err(e) = apikey::set(apikey::Which::Api, &k) {
                    error.set_label(&crate::api::humanize(&e));
                    error.set_visible(true);
                    reset(&save, &spinner);
                    return;
                }
                apikey::forget_copies();
                if !crate::alerts::all_alerts().is_empty() || crate::alerts::guide_running() {
                    apikey::keep_copies();
                }
                key.set_text("");
                done();
            });
        })
    };
    {
        let c = check.clone();
        save.connect_clicked(move |_| c());
    }
    {
        let c = check.clone();
        key.connect_entry_activated(move |_| c());
    }
    {
        let c = check.clone();
        gtfs_entry.connect_entry_activated(move |_| c());
    }
    // For tests on a device: LIJNCTRL_TEST_KEY (and LIJNCTRL_TEST_GTFS_KEY) fill in the keys and check them.
    if let Ok(k) = crate::hook!("LIJNCTRL_TEST_KEY") {
        key.set_text(&k);
        if let Ok(g) = crate::hook!("LIJNCTRL_TEST_GTFS_KEY") {
            gtfs_entry.set_text(&g);
        }
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(800), move || check());
    }
    widgets::scroll(&col).upcast()
}

/// First start (or the key can't be read any more): the key screen fills the window.
pub fn first_run_page(win: &Window) -> adw::NavigationPage {
    let unreadable = apikey::has(apikey::Which::Api) && apikey::get(apikey::Which::Api).is_none();
    let w = win.clone();
    let form = key_form(win, true, unreadable, Rc::new(move || w.show_root()));
    let tv = adw::ToolbarView::new();
    tv.set_content(Some(&form));
    adw::NavigationPage::builder().title("LijnCtrl").tag("setup").child(&tv).build()
}

/// Closes this page if it is still the one in sight. (De Lijn's answer can come after you left it.)
fn close_own(win: &Window, page: Option<adw::NavigationPage>) {
    if page.is_some() && win.nav().visible_page() == page {
        win.pop();
    }
}

/// "Change API key" from the You page.
pub fn open_change_key(win: &Window) {
    let w = win.clone();
    let own: Rc<glib::WeakRef<adw::NavigationPage>> = Rc::default();
    let form = {
        let own = own.clone();
        key_form(win, false, false, Rc::new(move || close_own(&w, own.upgrade())))
    };
    let (page, _) = widgets::page(t("Change API key"), &form);
    own.set(Some(&page));
    win.push(&page);
}

/// The optional GTFS Realtime key, for live bus and tram positions on the maps.
pub fn open_gtfs_key(win: &Window) {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 14);
    col.set_margin_start(20);
    col.set_margin_end(20);
    col.set_margin_top(8);
    col.set_margin_bottom(24);
    col.append(&widgets::text(t("With this key, LijnCtrl shows where your bus or tram is right now: on a trip's map (the map button on a trip page) and on the route planner's map, with its line number and which way it's heading, updated every few seconds."), &["dim-label"]));
    let steps = gtk::Box::new(gtk::Orientation::Vertical, 10);
    steps.set_margin_start(20);
    steps.set_margin_end(20);
    steps.set_margin_top(18);
    steps.set_margin_bottom(18);
    steps.append(&widgets::text(t("On data.delijn.be, open Products, subscribe to GTFS Realtime (free), and copy that subscription's primary key here. It's a different key from the one LijnCtrl already uses."), &[]));
    let w = win.clone();
    let portal = widgets::secondary(t("Open data.delijn.be"), Some("adw-external-link-symbolic"), move |_| widgets::open_url(&w, gtfs::PORTAL_URL));
    portal.set_halign(gtk::Align::Start);
    widgets::wrapping(&portal);
    steps.append(&portal);
    col.append(&widgets::card(&steps, false));
    let has = apikey::has(apikey::Which::Gtfs);
    if has {
        col.append(&gtk::Label::builder().label(t("A GTFS Realtime key is saved.")).xalign(0.0).wrap(true).css_classes(["heading", "accent-text"]).build());
    }
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let entry = key_entry(if has { t("New GTFS Realtime key") } else { t("GTFS Realtime key") });
    list.append(&entry);
    col.append(&list);
    let note = widgets::text(t("Checked with De Lijn, then stored encrypted on this phone"), &["dim-label", "caption"]);
    col.append(&note);
    let save = widgets::cta(t("Check and save"), None, |_| {});
    save.set_sensitive(false);
    // (In large text its words made the whole page wider than the screen.)
    widgets::wrapping(&save);
    col.append(&save);
    if has {
        let w = win.clone();
        let rm = gtk::Button::builder().label(t("Remove the key")).css_classes(["flat", "error-text"]).halign(gtk::Align::Start).build();
        crate::ui::fit::button(&rm);
        rm.connect_clicked(move |_| {
            if apikey::clear(apikey::Which::Gtfs) {
                w.pop();
            } else {
                w.toast(t(apikey::NOT_SAVED));
            }
        });
        col.append(&rm);
    }
    col.append(&widgets::text(t("The key is only sent to De Lijn (api.delijn.be), the same as your main key, and is stored encrypted on this phone, sealed with your PIN while the app lock is on. While a map with live vehicles is open, LijnCtrl downloads De Lijn's live feed (about 250 KB) to find the vehicle, then asks for just that vehicle every 3 seconds."), &["dim-label", "caption"]));
    {
        let (save, note) = (save.clone(), note.clone());
        entry.connect_changed(move |e| {
            save.set_sensitive(!e.text().trim().is_empty());
            note.set_label(t("Checked with De Lijn, then stored encrypted on this phone"));
            note.remove_css_class("error-text");
        });
    }
    let go: Rc<dyn Fn()> = {
        let (entry, save, note, win) = (entry.clone(), save.clone(), note.clone(), win.clone());
        Rc::new(move || {
            let k = entry.text().trim().to_string();
            if k.is_empty() || !save.is_sensitive() {
                return;
            }
            save.set_sensitive(false);
            save.set_label(t("Checking with De Lijn…"));
            let (entry, save, note, win) = (entry.clone(), save.clone(), note.clone(), win.clone());
            rt::spawn_local(async move {
                let k2 = k.clone();
                let r = rt::run(async move { gtfs::check(k2).await }).await;
                save.set_label(t("Check and save"));
                match r {
                    Ok(()) => {
                        if let Err(e) = apikey::set(apikey::Which::Gtfs, &k) {
                            note.set_label(&crate::api::humanize(&e));
                            note.add_css_class("error-text");
                            save.set_sensitive(true);
                            return;
                        }
                        entry.set_text("");
                        close_own(&win, entry.ancestor(adw::NavigationPage::static_type()).and_downcast());
                    }
                    Err(e) => {
                        note.set_label(&crate::api::humanize(&e));
                        note.add_css_class("error-text");
                        save.set_sensitive(true);
                    }
                }
            });
        })
    };
    {
        let g = go.clone();
        save.connect_clicked(move |_| g());
    }
    entry.connect_entry_activated(move |_| go());
    let (page, _) = widgets::page(t("Live buses and trams"), &widgets::scroll(&col));
    win.push(&page);
}

/// The keyring doesn't answer, so the API key and the saved stops can't be read yet. The next screen
/// comes by itself (data/start.rs).
pub fn waiting_page() -> adw::NavigationPage {
    let v = widgets::empty_with_button("system-lock-screen-symbolic", t("Your saved stops can't be read now"), Some(t("This phone's keyring isn't answering, and it keeps the keys to your saved stops and your API key. Nothing is lost: LijnCtrl goes on by itself when the keyring answers.")), t("Try again"), crate::data::start::try_now);
    let tv = adw::ToolbarView::new();
    tv.set_content(Some(&v));
    adw::NavigationPage::builder().title("LijnCtrl").tag("waiting").child(&tv).build()
}

/// The saved stops, lines and routes are encrypted and can't be opened. Nothing was deleted: try
/// again, or start empty (keeping the unreadable file aside).
pub fn unreadable_page(win: &Window) -> adw::NavigationPage {
    let w = win.clone();
    let v = widgets::empty_with_button("system-lock-screen-symbolic", t("Can't open your saved stops"), Some(t("Your saved stops, lines and routes are stored encrypted on this phone, and the key that opens them is missing from the keyring or no longer matches. Nothing has been deleted or changed. Try again first; restarting the phone can help too.")), t("Try again"), move || {
        saved::load();
        w.show_root();
    });
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    v.set_vexpand(true);
    b.append(&v);
    let empty = gtk::Button::builder().label(t("Start empty")).css_classes(["flat", "dim-label"]).halign(gtk::Align::Center).margin_bottom(16).build();
    let w = win.clone();
    empty.connect_clicked(move |_| {
        let w2 = w.clone();
        widgets::confirm(&w, t("Start with nothing saved?"), Some(t("Only do this if trying again doesn't help. The saved stops, lines and routes that can't be opened are kept aside on this phone, not deleted, but LijnCtrl won't show them. Your API key and settings are not affected.")), t("Start empty"), true, move || {
            if saved::start_empty() {
                w2.show_root();
            } else {
                w2.toast(t("This couldn't be set aside, so nothing has changed. Is this phone's storage full?"));
            }
        });
    });
    b.append(&empty);
    let tv = adw::ToolbarView::new();
    tv.set_content(Some(&b));
    adw::NavigationPage::builder().title("LijnCtrl").tag("unreadable").child(&tv).build()
}
