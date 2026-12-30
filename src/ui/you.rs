// SPDX-License-Identifier: GPL-3.0-only
//! The You page, opened from the profile picture (YouScreen.kt): your API key, settings, and about.

use adw::prelude::*;

use crate::data::{apikey, saved};
use crate::i18n::{f, p, t};
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

const SPONSOR_URL: &str = "https://github.com/sponsors/VoidedKN0X";
const REPO_URL: &str = "https://github.com/VoidedKN0X/LijnCtrl-Linux";
const ISSUES_URL: &str = "https://github.com/VoidedKN0X/LijnCtrl-Linux/issues";
const LICENCE_URL: &str = "https://www.gnu.org/licenses/gpl-3.0.html";
const PORTAL_URL: &str = "https://data.delijn.be/";

pub fn open(win: &Window) {
    let body = widgets::column();
    let header = gtk::Box::builder().spacing(16).margin_start(20).margin_end(20).margin_top(10).margin_bottom(12).build();
    let badge = gtk::Image::builder().icon_name("lijn-bus-symbolic").pixel_size(32).css_classes(["icon-tile"]).build();
    badge.set_size_request(68, 68);
    badge.set_valign(gtk::Align::Center);
    header.append(&badge);
    let names = gtk::Box::new(gtk::Orientation::Vertical, 4);
    names.set_hexpand(true);
    names.set_valign(gtk::Align::Center);
    names.append(&gtk::Label::builder().label("LijnCtrl").xalign(0.0).css_classes(["title-2"]).build());
    let count = gtk::Label::builder().xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["mono", "dim-label"]).build();
    names.append(&count);
    header.append(&names);
    body.append(&header);
    let fill_count = {
        let count = count.clone();
        move || count.set_label(&format!("api.delijn.be · {}", p("{n} saved stop", "{n} saved stops", saved::get().stops.len() as i64, &[])))
    };
    fill_count();
    saved::watch(&count, fill_count);

    let g = Group::new(Some(t("De Lijn API"))).with_footer(t("LijnCtrl uses your own key for De Lijn's open data, so nothing goes through anyone else's servers."));
    let w = win.clone();
    g.add(&widgets::nav_row(t("Change API key"), Some(t("Saved encrypted on this phone")), Some("lijn-key-symbolic"), move || crate::ui::setup::open_change_key(&w)));
    let w = win.clone();
    g.add(&widgets::nav_row(t("Developer portal"), Some(t("Your account and subscriptions on data.delijn.be")), Some("web-browser-symbolic"), move || widgets::open_url(&w, PORTAL_URL)));
    let w = win.clone();
    let rm = widgets::button_row(t("Remove API key"), None, Some("user-trash-symbolic"), move || {
        let w2 = w.clone();
        widgets::confirm(&w, t("Remove your API key?"), Some(t("LijnCtrl can't show departures without it, so you'll be asked for a key again. Your saved stops stay.")), t("Remove"), true, move || {
            if apikey::clear(apikey::Which::Api) {
                w2.show_root();
            } else {
                w2.toast(t(apikey::NOT_SAVED));
            }
        });
    });
    rm.add_css_class("error-text");
    g.add(&rm);
    body.append(&g.root);

    let g = Group::new(Some(t("App")));
    let w = win.clone();
    g.add(&widgets::nav_row(t("Settings"), None, Some("emblem-system-symbolic"), move || crate::ui::settings::open(&w)));
    body.append(&g.root);

    let about = Group::new(Some(t("About"))).with_footer(t("Departures, stops and disruptions come from De Lijn's open data. LijnCtrl isn't made or endorsed by De Lijn."));
    for (title, sub, icon, url) in [
        (t("Report a bug"), t("Found a problem or have an idea? Open an issue on GitHub"), "dialog-warning-symbolic", ISSUES_URL),
        (t("Source code"), t("github.com/VoidedKN0X/LijnCtrl-Linux"), "text-x-generic-symbolic", REPO_URL),
        (t("Licence"), t("GNU General Public License v3.0"), "x-office-document-symbolic", LICENCE_URL),
    ] {
        let w = win.clone();
        about.add(&widgets::nav_row(title, Some(sub), Some(icon), move || widgets::open_url(&w, url)));
    }
    body.append(&about.root);

    // Donations: the one accent button on the page.
    let w = win.clone();
    let support = widgets::cta(t("Support LijnCtrl"), Some("starred-symbolic"), move |_| widgets::open_url(&w, SPONSOR_URL));
    support.set_margin_start(20);
    support.set_margin_end(20);
    support.set_margin_top(16);
    body.append(&support);
    let sub = widgets::text(t("LijnCtrl is free and open source. Sponsor development on GitHub"), &["dim-label", "caption"]);
    sub.set_justify(gtk::Justification::Center);
    sub.set_xalign(0.5);
    sub.set_margin_start(20);
    sub.set_margin_end(20);
    sub.set_margin_top(8);
    body.append(&sub);
    for s in [f("LijnCtrl {a0} · VKNXWorks", &[("a0", &env!("CARGO_PKG_VERSION"))]).to_uppercase(), t("GOOGLE-FREE · TELEMETRY-FREE · AARCH64").to_string()] {
        body.append(&gtk::Label::builder().label(s).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).justify(gtk::Justification::Center).css_classes(["ctrl-label"]).margin_top(10).build());
    }
    let (page, _) = widgets::page(t("You"), &widgets::scroll(&body));
    win.push(&page);
}
