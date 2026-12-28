// SPDX-License-Identifier: GPL-3.0-only
//! LijnCtrl for Linux phones: live De Lijn bus and tram departures for your stops, on GTK4/libadwaita.

/// A test or debug hook from the environment (`<APP>_TAB`, …): only in builds with the
/// `testhooks` feature; release builds don't read (or contain) them.
#[macro_export]
macro_rules! hook {
    ($name:literal) => {{
        #[cfg(feature = "testhooks")]
        let v = std::env::var($name);
        #[cfg(not(feature = "testhooks"))]
        let v: ::std::result::Result<String, ::std::env::VarError> = Err(std::env::VarError::NotPresent);
        v
    }};
}

/// Forgets a test hook once it has been used (testhooks builds only).
#[macro_export]
macro_rules! unhook {
    ($name:literal) => {{
        #[cfg(feature = "testhooks")]
        unsafe {
            std::env::remove_var($name)
        };
    }};
}

mod alerts;
mod api;
mod data;
mod haptic;
mod i18n;
// (Shared: each app uses the part it needs.)
#[allow(dead_code)]
mod intact;
mod leave;
mod location;
mod ntfyctrl;
mod repo;
mod rt;
mod saved;
mod theme;
mod time;
mod ui;

use adw::prelude::*;
use gtk::gio;


/// The app id. LIJNCTRL_TEST=1 gives a test instance its own (com.vknxworks.LijnCtrl.Test), with its
/// own D-Bus name, notifications and keyring items, so it never talks to your running LijnCtrl or
/// reads its keys. Use it with temporary XDG_CONFIG_HOME / XDG_DATA_HOME / XDG_CACHE_HOME.
pub fn app_id() -> &'static str {
    static ID: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    ID.get_or_init(|| if crate::hook!("LIJNCTRL_TEST").is_ok_and(|v| v == "1") { "com.vknxworks.LijnCtrl.Test" } else { "com.vknxworks.LijnCtrl" })
}

fn main() -> gtk::glib::ExitCode {
    // The main thread owns the main context from here on: a thread that is ready before run() starts would take it otherwise, and the app wouldn't open.
    let context = gtk::glib::MainContext::default();
    let _main = context.acquire();
    data::guard::harden_process();
    // How the lock's file is, before anything is written.
    data::lock::init();
    let _ = rt::rt();
    // "Forgot PIN?" that was cut off is finished before anything shows.
    if data::reset::pending() {
        data::reset::finish();
    }
    // The app lock's state in the keyring and in the app's files are brought in line, off the start
    // path (it asks the keyring). A lock that was taken off by deleting a file comes back on.
    std::thread::spawn(|| {
        let turned_on = data::lock::reconcile();
        gtk::glib::MainContext::default().invoke(move || ui::lock::settled(turned_on));
    });
    gio::resources_register_include!("lijnctrl.gresource").expect("bundled resources");
    let app = adw::Application::builder().application_id(app_id()).flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    app.connect_startup(|app| {
        // The phone locks its screen or goes to sleep: LijnCtrl locks with it.
        data::guard::on_screen_lock(|| {
            if data::lock::enabled() && data::lock::is_open() {
                ui::lock::lock_now();
            }
        });
        #[cfg(feature = "testhooks")]
        ui::soak::font("LIJNCTRL_TEST_FONT");
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::IconTheme::for_display(&d).add_resource_path("/com/vknxworks/LijnCtrl/icons");
        }
        let p = data::prefs::load();
        theme::init("/com/vknxworks/LijnCtrl", &p.theme, p.wallpaper_colour, p.reduce_transparency);
        data::start::run();
        let quit = gio::SimpleAction::new("quit", None);
        let a = app.clone();
        quit.connect_activate(move |_, _| a.quit());
        app.add_action(&quit);
        // A tapped notification ("" opens the app as it was).
        let open = gio::SimpleAction::new("open", Some(gtk::glib::VariantTy::STRING));
        let a = app.clone();
        open.connect_activate(move |_, v| {
            activate(&a, true);
            // Behind the app lock or before setup is done it waits for the tabs.
            if let Some(target) = v.and_then(|v| v.str().map(str::to_owned)).filter(|s| !s.is_empty()) {
                ui::home::request_launch(&target);
            }
        });
        app.add_action(&open);
        alerts::start(app);
        // NtfyCtrl's timer wakes LijnCtrl (without a window) for the disruption check.
        ntfyctrl::install_action(app, alerts::on_wake);
    });
    app.connect_command_line(|app, cl| {
        let args: Vec<String> = cl.arguments().iter().map(|a| a.to_string_lossy().to_string()).collect();
        let background = args.iter().any(|a| a == "--background");
        let go = args.iter().find_map(|a| match a.as_str() {
            "--go-home" => Some("go/HOME"),
            "--go-to-work" => Some("go/WORK"),
            _ => None,
        });
        if let Some(g) = go {
            ui::home::request_launch(g);
        }
        activate(app, !background || go.is_some());
        0.into()
    });
    app.connect_shutdown(|_| data::later::last_try(data::saved::seal_now));
    app.connect_activate(|app| activate(app, true));
    app.run()
}

fn activate(app: &adw::Application, show: bool) {
    if let Some(w) = ui::window::Window::current() {
        if show {
            // Locked before it's on the screen again, not once it is.
            ui::lock::before_showing();
            w.present();
        }
        return;
    }
    if !show && !alerts::keeps_running() {
        // Started at login with nothing to do.
        return;
    }
    let win = ui::window::Window::new(app);
    win.start();
    if show {
        win.present();
    }
}
