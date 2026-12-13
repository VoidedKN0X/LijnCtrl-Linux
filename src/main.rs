// SPDX-License-Identifier: GPL-3.0-only
//! LijnCtrl for Linux phones: live De Lijn bus and tram departures for your stops, on GTK4/libadwaita.

mod alerts;
mod api;
mod data;
mod i18n;
mod location;
mod repo;
mod rt;
mod theme;
mod time;
mod ui;

use adw::prelude::*;
use gtk::gio;


pub const APP_ID: &str = "com.vknxworks.LijnCtrl";

fn main() -> gtk::glib::ExitCode {
    let _ = rt::rt();
    gio::resources_register_include!("lijnctrl.gresource").expect("bundled resources");
    let app = adw::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    app.connect_startup(|app| {
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::IconTheme::for_display(&d).add_resource_path("/com/vknxworks/LijnCtrl/icons");
        }
        let p = data::prefs::load();
        theme::init("/com/vknxworks/LijnCtrl", &p.theme);
        theme::set_options(p.system_accent, p.reduce_transparency);
        data::apikey::init();
        data::saved::load();
        let quit = gio::SimpleAction::new("quit", None);
        let a = app.clone();
        quit.connect_activate(move |_, _| a.quit());
        app.add_action(&quit);
        // A tapped notification ("" opens the app as it was).
        let open = gio::SimpleAction::new("open", Some(gtk::glib::VariantTy::STRING));
        let a = app.clone();
        open.connect_activate(move |_, v| {
            activate(&a, true);
            if let (Some(target), Some(w)) = (v.and_then(|v| v.str().map(str::to_owned)).filter(|s| !s.is_empty()), ui::window::Window::current()) {
                ui::open_target(&w, &target);
            }
        });
        app.add_action(&open);
        alerts::start(app);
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
    app.connect_activate(|app| activate(app, true));
    app.run()
}

fn activate(app: &adw::Application, show: bool) {
    if let Some(w) = ui::window::Window::current() {
        if show {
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
