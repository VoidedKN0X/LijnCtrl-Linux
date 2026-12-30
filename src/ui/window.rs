// SPDX-License-Identifier: GPL-3.0-only
//! The one window (AppRoot.kt): the setup screen until there's an API key, the "can't open your saved
//! stops" screen when the saved file can't be decrypted, otherwise the tabs with pushed screens on
//! top; toasts; and the app lock watching when you leave and come back.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;

use crate::i18n::t;
use crate::data::{apikey, lock, saved};

#[derive(Clone)]
pub struct Window(Rc<Inner>);

struct Inner {
    win: adw::ApplicationWindow,
    nav: adw::NavigationView,
    toasts: adw::ToastOverlay,
    tabs: RefCell<Option<adw::ViewStack>>,
    /// What's at the bottom of the navigation stack: "home", "setup" or "unreadable".
    root: RefCell<String>,
}

thread_local! {
    static CURRENT: RefCell<Option<Window>> = const { RefCell::new(None) };
}

impl Window {
    pub fn new(app: &adw::Application) -> Self {
        let nav = adw::NavigationView::new();
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&nav));
        let win = adw::ApplicationWindow::builder()
            .application(app)
            .title("LijnCtrl")
            .default_width(400)
            .default_height(800)
            .width_request(360)
            .height_request(120)
            .build();
        crate::ui::cover::install(&win, &toasts);
        crate::ui::calm::dialogs(&win);
        crate::ui::inview::pages(&win);
        crate::ui::widgets::watch_press(&win);
        // With alerts running, closing the window keeps LijnCtrl running in the background.
        win.connect_close_request(|w| {
            crate::ui::lock::on_background();
            if crate::alerts::keeps_running() {
                w.set_visible(false);
                gtk::glib::Propagation::Stop
            } else {
                gtk::glib::Propagation::Proceed
            }
        });
        win.connect_is_active_notify(|w| {
            if w.is_active() {
                crate::data::start::try_now();
                crate::ui::lock::on_foreground();
            } else {
                crate::ui::lock::on_background();
            }
        });
        // Closed screens are freed (release.rs).
        crate::ui::release::watch(&win, &nav);
        let this = Self(Rc::new(Inner { win, nav, toasts, tabs: RefCell::new(None), root: RefCell::new(String::new()) }));
        CURRENT.with(|c| c.replace(Some(this.clone())));
        this
    }

    pub fn current() -> Option<Window> {
        CURRENT.with(|c| c.borrow().clone())
    }
    pub fn present(&self) {
        self.0.win.present();
    }
    pub fn widget(&self) -> &adw::ApplicationWindow {
        &self.0.win
    }
    pub fn nav(&self) -> &adw::NavigationView {
        &self.0.nav
    }
    pub fn push(&self, p: &adw::NavigationPage) {
        self.0.nav.push(p);
    }
    pub fn pop(&self) {
        self.0.nav.pop();
    }
    /// Closes every pushed screen.
    pub fn pop_to_root(&self) {
        let stack = self.0.nav.navigation_stack();
        if let Some(first) = stack.item(0).and_downcast::<adw::NavigationPage>() {
            self.0.nav.pop_to_page(&first);
        }
    }
    /// Messages sit above the floating tab bar while the tabs show, not on it.
    fn lift_toasts(&self) {
        if self.0.nav.visible_page().and_then(|p| p.tag()).is_some_and(|t| t == "home") {
            self.0.toasts.add_css_class("above-bar");
        } else {
            self.0.toasts.remove_css_class("above-bar");
        }
    }
    pub fn toast(&self, t: &str) {
        // A long text wraps instead of being cut off at the edge of the message.
        let toast = adw::Toast::new("");
        // Fewer characters a line when the text is large, or the message is measured wider than the
        // screen, too low for its lines, and the first and last line are cut off.
        let chars = (30.0 * 98304.0 / gtk::Settings::default().map_or(98304, |s| s.gtk_xft_dpi()).max(98304) as f64) as i32;
        // (But as many as its longest word has, up to 19: a word stays whole where there is room.)
        let chars = t.split_whitespace().map(|w| w.chars().count() as i32).max().unwrap_or(0).min(19).max(chars);
        let label = gtk::Label::builder().label(t).wrap(t.chars().count() > chars as usize).wrap_mode(gtk::pango::WrapMode::WordChar).max_width_chars(chars).justify(gtk::Justification::Center).build();
        toast.set_custom_title(Some(&label));
        toast.set_timeout(4);
        self.lift_toasts();
        self.0.toasts.add_toast(toast);
    }
    pub fn set_tabs(&self, s: Option<adw::ViewStack>) {
        self.0.tabs.replace(s);
    }
    pub fn is_home(&self) -> bool {
        *self.0.root.borrow() == "home"
    }
    /// Shows a main tab ("stops", "nearby", "plan", "search"), closing pushed screens.
    pub fn select_tab(&self, name: &str) {
        if !self.is_home() {
            return;
        }
        self.pop_to_root();
        let s_now = self.0.tabs.borrow().clone();
        if let Some(s) = s_now.as_ref() {
            s.set_visible_child_name(name);
        }
    }

    /// The right screen at the bottom of the stack: setup, unreadable saved data, or the tabs.
    pub fn show_root(&self) {
        let locked = lock::enabled() && !lock::is_open();
        let want = if locked && *self.0.root.borrow() != "home" {
            // Nothing is built or loaded behind the lock screen until it's unlocked.
            "locked"
        } else if locked {
            "home"
        } else if crate::data::start::waiting() {
            "waiting"
        } else if apikey::get(apikey::Which::Api).is_none() {
            "setup"
        } else if saved::state() == saved::State::Unreadable {
            "unreadable"
        } else {
            "home"
        };
        if *self.0.root.borrow() == want {
            return;
        }
        self.0.root.replace(want.into());
        self.0.tabs.replace(None);
        let page = match want {
            "locked" => adw::NavigationPage::builder().title("LijnCtrl").tag("locked").child(&gtk::Box::new(gtk::Orientation::Vertical, 0)).build(),
            "setup" => crate::ui::setup::first_run_page(self),
            "waiting" => crate::ui::setup::waiting_page(),
            "unreadable" => crate::ui::setup::unreadable_page(self),
            _ => crate::ui::home::page(self),
        };
        // The screens it replaces are freed (release.rs), like closed ones.
        let old: Vec<gtk::Widget> = self.0.nav.navigation_stack().iter::<gtk::Widget>().flatten().collect();
        self.0.nav.replace(&[page]);
        for p in old {
            crate::ui::release::removed(&p);
        }
        if want == "home" {
            crate::ui::home::after_start(self);
        }
    }

    /// Builds the first screen (and the lock screen over it when the app lock is on).
    pub fn start(&self) {
        // For tests on a device: LIJNCTRL_IMPORT=export.json applies an export (as Import does, without asking).
        if let Some(text) = crate::hook!("LIJNCTRL_IMPORT").ok().and_then(|f| std::fs::read_to_string(f).ok()) {
            if let Ok(e) = crate::data::backup::parse(&text) {
                saved::update(|d| crate::data::backup::apply_saved(d, &e));
                let p = crate::data::prefs::update(|p| crate::data::backup::apply_settings(p, &e.settings));
                crate::theme::apply(&p.theme);
            }
        }
        // LIJNCTRL_CHECK_DISRUPTIONS=1 looks for disruptions (and notifies) 15 seconds after start.
        if crate::hook!("LIJNCTRL_CHECK_DISRUPTIONS").is_ok() {
            gtk::glib::timeout_add_seconds_local_once(15, || crate::alerts::check_disruptions(false));
        }
        self.show_root();
        if lock::enabled() && !lock::is_open() {
            crate::ui::lock::lock_screen(self);
        }
        tell_unreadable(self.widget());
        let me = self.clone();
        crate::saved::on_failure(move || {
            let now = me.widget().is_visible() && !(crate::data::lock::enabled() && !crate::data::lock::is_open());
            if now {
                me.toast(crate::i18n::t("This couldn't be saved. Is this phone's storage full?"));
            }
            now
        });
        crate::saved::later();
    }
}

/// Says once what of the app's own files couldn't be read. (Saved stops that can't be opened at all have a page
/// of their own.)
/// Not behind the app lock: the note stays until it is unlocked (lock.rs asks again then).
pub fn tell_unreadable(win: &adw::ApplicationWindow) {
    if crate::ui::cover::shown(win) {
        return;
    }
    let dir = crate::data::prefs::dir();
    crate::ui::unreadable::tell(win, &[
        (dir.join("settings.json"), t("Settings: some are back to what they were at the start, and route planning and remembering routes are off. Check them.")),
        (dir.join("keys.json"), t("API keys: you may have to enter them again.")),
        (dir.join("saved.json"), t("Saved stops, lines and routes: some may be missing.")),
        (dir.join("bus_alerts.json"), t("Bus alerts: some may be missing.")),
        (crate::data::lock::lost_file(), t("App lock: what it saved was damaged, so the lock is off now. Set a PIN again.")),
    ]);
}
