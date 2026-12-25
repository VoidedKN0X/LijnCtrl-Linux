// SPDX-License-Identifier: GPL-3.0-only
//! Settings (SettingsScreen.kt, ExportGroup.kt): departures, Nearby, the route planner, alerts, live
//! vehicles, export and import, appearance, and privacy and security (the app lock).

use adw::prelude::*;

use crate::data::{apikey, backup, lock, prefs, saved};
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::lock::Request;
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

pub fn open(win: &Window) {
    let body = widgets::column();
    let (page, _) = widgets::page(t("Settings"), &widgets::scroll(&body));
    fill(win, &body);
    let (w, b) = (win.clone(), body.clone());
    // Coming back from the PIN or key screens: show the current state.
    page.connect_showing(move |_| fill(&w, &b));
    win.push(&page);
}

/// "Run in the background", for bus and disruption alerts and the leave reminders.
pub fn background_row(on: bool) -> adw::SwitchRow {
    let sub = if crate::alerts::via_ntfyctrl() {
        t("NtfyCtrl wakes LijnCtrl for disruption checks and leave reminders, so it only stays running while a bus alert is set. Off: no alerts or reminders while it's closed.")
    } else {
        t("Keeps LijnCtrl running after you close it, and starts it when you log in, for alerts and leave reminders. Off: none of them while it's closed.")
    };
    widgets::switch_row(t("Run in the background"), Some(sub), Some("lijn-departures-symbolic"), on, |v| {
        prefs::update(|p| p.run_in_background = v);
        crate::alerts::apply();
    })
}

fn fill(win: &Window, body: &gtk::Box) {
    widgets::clear(body);
    let p = prefs::load();

    let g = Group::new(Some(t("Departures"))).with_footer(t("Departures refresh every 30 seconds while they're on screen. Times are Belgian time."));
    g.add(&widgets::choice_row(win, t("Show times as"), Some("preferences-system-time-symbolic"), vec![("MINUTES".to_string(), t("Minutes to go (\"4 min\")").to_string()), ("CLOCK".into(), t("Clock time (\"14:32\")").into())], p.time_style.clone(), |v| {
        prefs::update(|p| p.time_style = v.clone());
    }));
    let langs: Vec<(String, String)> = prefs::MESSAGE_LANGUAGES.iter().map(|(n, _, l)| (n.to_string(), l.to_string())).collect();
    g.add(&widgets::choice_row(win, t("Language of disruption messages"), Some("preferences-desktop-locale-symbolic"), langs, p.message_language_name().to_string(), |v| {
        prefs::update(|p| p.message_language = Some(v.clone()));
    }));
    body.append(&g.root);

    let g = Group::new(Some(t("Nearby"))).with_footer(t("The map shows map tiles from OpenStreetMap (tile.openstreetmap.org), which sees the area you're looking at. Stops and departures still only come from De Lijn."));
    g.add(&widgets::choice_row(win, t("Distance for nearby stops"), Some("lijn-near-me-symbolic"), prefs::NEARBY_RADII.iter().map(|m| (*m, f("Within {a0} m", &[("a0", m)]))).collect(), p.nearby_radius, |v| {
        prefs::update(|p| p.nearby_radius = v);
    }));
    body.append(&g.root);

    let g = Group::new(Some(t("Route planner"))).with_footer(t("Route planning and address search use Transitous (transitous.org), a free, open-source community service with every operator in Belgium (De Lijn, NMBS/SNCB, STIB/MIVB, TEC) and live delays. While this is on, the start and end of routes you plan, and the addresses and places you search for, are sent to Transitous. Stops, departures and everything else still come from De Lijn only."));
    let (w, b) = (win.clone(), body.clone());
    g.add(&widgets::switch_row(t("Use Transitous"), Some(t("For route planning and finding addresses and places")), Some("lijn-directions-symbolic"), p.use_transitous, move |v| {
        prefs::update(|p| p.use_transitous = v);
        let (w, b) = (w.clone(), b.clone());
        gtk::glib::idle_add_local_once(move || fill(&w, &b));
    }));
    g.add(&widgets::switch_row(t("Remember recent routes"), Some(t("The last 15 from and to places you planned, kept on this phone only. Turning this off forgets them.")), Some("document-open-recent-symbolic"), p.plan_history, |v| {
        prefs::update(|p| p.plan_history = v);
        // Turning it off also forgets what was kept.
        if !v {
            saved::clear_history();
        }
    }));
    if p.use_transitous {
        let w = win.clone();
        g.add(&widgets::nav_row(t("Transitous data sources"), Some(t("transitous.org/sources")), Some("help-about-symbolic"), move || widgets::open_url(&w, crate::api::transitous::SOURCES_URL)));
    }
    body.append(&g.root);

    let g = Group::new(Some(t("Alerts"))).with_footer(t("For \"your bus is almost here\", open a trip from your stop and tap the bell at the top: LijnCtrl watches that bus's live time and alerts you a few minutes before it arrives."));
    let sub = if lock::enabled() { t("Needs the app lock off: with it on, your key is sealed with your PIN and can't be read while the app is closed") } else { t("A notification when De Lijn reports a disruption on your saved stops or lines (checked every half hour)") };
    g.add(&widgets::switch_row(t("Disruption alerts"), Some(sub), Some("lijn-bell-symbolic"), p.disruption_alerts, |v| {
        prefs::update(|p| p.disruption_alerts = v);
        crate::alerts::apply();
        // The first look only remembers what's already going on.
        if v {
            crate::alerts::check_disruptions(true);
        }
    }));
    g.add(&background_row(p.run_in_background));
    body.append(&g.root);

    let g = Group::new(Some(t("Live buses and trams"))).with_footer(t("Shows where your bus or tram is right now on the trip map and the route map, from De Lijn's live vehicle feed. This needs a second, free key from De Lijn: the GTFS Realtime subscription."));
    let w = win.clone();
    g.add(&widgets::nav_row(t("GTFS Realtime key"), Some(if apikey::has(apikey::Which::Gtfs) { t("Saved: buses and trams show live on the maps") } else { t("Not set: tap to add one") }), Some("lijn-bus-symbolic"), move || crate::ui::setup::open_gtfs_key(&w)));
    body.append(&g.root);

    body.append(&export_group(win).root);

    let g = Group::new(Some(t("Appearance")));
    let themes = vec![("system".to_string(), t("Follow system").to_string()), ("dark".into(), t("Dark").into()), ("light".into(), t("Light").into()), ("black".into(), t("Pure black").into())];
    g.add(&widgets::choice_row(win, t("Theme"), Some("preferences-desktop-appearance-symbolic"), themes, p.theme.clone(), |v| {
        prefs::update(|p| p.theme = v.clone());
        crate::theme::apply(&v);
    }));
    g.add(&widgets::switch_row(t("Colour from wallpaper"), Some(t("Use your wallpaper's colour as the accent instead of this app's own")), Some("preferences-color-symbolic"), p.wallpaper_colour, |on| {
        let p = prefs::update(|p| p.wallpaper_colour = on);
        crate::theme::set_options(p.wallpaper_colour, p.reduce_transparency);
    }));
    g.add(&widgets::switch_row(t("Reduce transparency"), Some(t("Solid panels instead of glass, nothing blurred")), Some("view-reveal-symbolic"), p.reduce_transparency, |on| {
        let p = prefs::update(|p| p.reduce_transparency = on);
        crate::theme::set_options(p.wallpaper_colour, p.reduce_transparency);
    }));
    body.append(&g.root);

    let lock_on = lock::enabled();
    let g = Group::new(Some(t("Privacy and security")));
    if lock_on {
        g.set_footer(Some(t("While LijnCtrl is locked, nothing is loaded and your API key is only stored encrypted with your PIN.")));
    }
    let w = win.clone();
    g.add(&widgets::switch_row(t("App lock"), Some(t("Ask for an app PIN (and optionally your fingerprint) when opening LijnCtrl. While locked, your API key stays encrypted with the PIN.")), Some("system-lock-screen-symbolic"), lock_on, move |on| {
        let w2 = w.clone();
        crate::ui::lock::pin_request(&w, if on { Request::Enable } else { Request::Disable }, move || w2.toast(t("Saved")));
    }));
    if lock_on {
        let w = win.clone();
        g.add(&widgets::nav_row(t("Change app PIN"), Some(&f("At least {a0} digits, separate from your phone's PIN", &[("a0", &lock::PIN_MIN)])), Some("dialog-password-symbolic"), move || {
            let w2 = w.clone();
            crate::ui::lock::pin_request(&w, Request::Change, move || w2.toast(t("Saved")));
        }));
        let fp = adw::SwitchRow::builder().title(t("Unlock with fingerprint")).subtitle(t("Only strong biometrics such as your fingerprint, checked by fprintd. The PIN is still needed after a restart and every 72 hours.")).active(lock::biometric_enabled()).build();
        fp.add_prefix(&widgets::row_tile("auth-fingerprint-symbolic"));
        let w = win.clone();
        let fp2 = fp.clone();
        fp.connect_active_notify(move |r| {
            widgets::haptic(if r.is_active() { crate::haptic::ON } else { crate::haptic::OFF });
            if r.is_active() == lock::biometric_enabled() {
                return;
            }
            if !r.is_active() {
                lock::disable_biometric();
                return;
            }
            let (w, fp2) = (w.clone(), fp2.clone());
            rt::spawn_local(async move {
                let fingers = crate::ui::lock::fingers().await;
                if fingers.as_deref().is_none_or(str::is_empty) {
                    w.toast(t("Set up a fingerprint on this phone first"));
                    fp2.set_active(false);
                    return;
                }
                w.toast(t("Confirm your fingerprint"));
                if crate::ui::lock::verify_fingerprint().await && lock::enable_biometric(&fingers.unwrap_or_default()) {
                    w.toast(t("Saved"));
                } else {
                    w.toast(t("Couldn't set up fingerprint unlock"));
                    fp2.set_active(false);
                }
            });
        });
        g.add(&fp);
        let opts = vec![
            ("IMMEDIATELY".to_string(), t("As soon as you leave the app").to_string()),
            ("MINUTE_1".into(), t("After 1 minute away").into()),
            ("MINUTES_5".into(), t("After 5 minutes away").into()),
            ("MINUTES_15".into(), t("After 15 minutes away").into()),
            ("HOUR_1".into(), t("After 1 hour away").into()),
            ("RESTART".into(), t("Only when the app restarts").into()),
        ];
        g.add(&widgets::choice_row(win, t("Lock again"), Some("preferences-system-time-symbolic"), opts, p.lock_timeout.clone(), |v| {
            prefs::update(|p| p.lock_timeout = v.clone());
        }));
    }
    body.append(&g.root);
}

/// Export and import of saved stops and settings: a JSON file you pick. No API keys, no PIN, no
/// security switches; an import shows what it will replace and asks first. The API keys have a file and
/// pages of their own (keysfile.rs).
fn export_group(win: &Window) -> Group {
    let g = Group::new(Some(t("Export and import"))).with_footer(t("A file with your saved stops and lines, line filters, Home and Work, and settings (look, times, message language, Nearby distance, Transitous and recent routes on or off). Never your PIN or app lock and privacy switches, and not your recent routes. Your API keys aren't in it either: they have a file of their own, always with a password."));
    let w = win.clone();
    g.add(&widgets::button_row(t("Export to a file"), Some(t("Saved stops, lines and settings")), Some("document-save-symbolic"), move || {
        let date = crate::time::today();
        let fd = gtk::FileDialog::builder().initial_name(format!("lijnctrl-saved-{date}.json")).build();
        crate::ui::lock::expect_return();
        let w2 = w.clone();
        fd.save(Some(w.widget()), gtk::gio::Cancellable::NONE, move |r| {
            let Ok(file) = r else { return };
            let Some(path) = file.path() else { return };
            // A file without them would look like a whole one, and importing it replaces them.
            if saved::state() != saved::State::Ready {
                w2.toast(t("Nothing was exported: your saved stops can't be opened right now."));
                return;
            }
            let now = crate::time::now();
            let l = crate::time::local(now);
            let off = crate::time::brussels_offset(now) / 3600;
            let created = format!("{}T{:02}:{:02}:{:02}+{:02}:00", l.date, l.hour, l.minute, l.second, off);
            let text = backup::export(&saved::get(), &prefs::load(), created);
            w2.toast(if std::fs::write(&path, text).is_ok() { t("Exported") } else { t("Couldn't write the file") });
        });
    }));
    let w = win.clone();
    g.add(&widgets::button_row(t("Import from a file"), Some(t("Replaces your saved stops, lines, Home and Work, after you confirm")), Some("document-open-symbolic"), move || {
        let fd = gtk::FileDialog::builder().build();
        crate::ui::lock::expect_return();
        let w2 = w.clone();
        fd.open(Some(w.widget()), gtk::gio::Cancellable::NONE, move |r| {
            let Ok(file) = r else { return };
            let Some(path) = file.path() else { return };
            let text = match std::fs::metadata(&path) {
                Ok(m) if m.len() as usize <= backup::MAX_BYTES => std::fs::read_to_string(&path).ok(),
                _ => None,
            };
            let parsed = match text {
                Some(t) => backup::parse(&t),
                None => Err(backup::ImportError::NotValid),
            };
            match parsed {
                Err(backup::ImportError::TooNew) => w2.toast(t("This file was made by a newer LijnCtrl. Update the app first.")),
                Err(_) => w2.toast(t("That isn't a LijnCtrl export")),
                Ok(e) => confirm_import(&w2, e),
            }
        });
    }));
    // A file of their own, always with a password.
    let w = win.clone();
    g.add(&widgets::nav_row(t("Export API keys"), Some(t("In a file with a password, for your other devices")), Some("dialog-password-symbolic"), move || crate::ui::keysfile::open_export(&w)));
    let w = win.clone();
    g.add(&widgets::nav_row(t("Import API keys"), Some(t("From a file you exported on another device")), Some("dialog-password-symbolic"), move || {
        let w2 = w.clone();
        crate::ui::keysfile::open_import(&w, false, move |_| w2.pop());
    }));
    g
}

fn confirm_import(win: &Window, e: backup::SettingsExport) {
    let current = saved::get();
    let places = [e.home.as_ref().map(|_| t("Home")), e.work.as_ref().map(|_| t("Work"))].into_iter().flatten().collect::<Vec<_>>().join(", ");
    let places = if places.is_empty() { t("none").to_string() } else { places };
    let tr = match e.settings.use_transitous {
        Some(true) => t("on"),
        Some(false) => t("off"),
        None => t("unchanged"),
    };
    let body = f(
        "Made on {a0}.\n\nSaved stops: {a1} (replaces your {a2})\nSaved lines: {a3} (replaces your {a4})\nHome and Work: {a5}\nTransitous: {a6}\n\nYour line filters and settings are replaced too. Your keys, PIN, app lock and privacy switches stay as they are.",
        &[("a0", &e.created.as_deref().map(|c| c.chars().take(10).collect::<String>()).unwrap_or_else(|| "?".into())), ("a1", &e.stops.len()), ("a2", &current.stops.len()), ("a3", &e.lines.len()), ("a4", &current.lines.len()), ("a5", &places), ("a6", &tr)],
    );
    // Nothing in the file, something here: that's said first, and the button says so by its colour.
    let empties = e.stops.is_empty() && e.lines.is_empty() && !(current.stops.is_empty() && current.lines.is_empty());
    let body = if empties { format!("{}\n\n{body}", t("There are no saved stops or lines in this file. Importing it removes the ones you have.")) } else { body };
    let w = win.clone();
    widgets::confirm(win, t("Import this file?"), Some(&body), t("Import"), empties, move || {
        if saved::state() != saved::State::Ready {
            w.toast(t("Couldn't import: your saved stops can't be changed right now"));
            return;
        }
        let ok = saved::update(|d| backup::apply_saved(d, &e));
        let p = prefs::update(|p| backup::apply_settings(p, &e.settings));
        crate::theme::apply(&p.theme);
        // Recent routes off in the file: the ones on this phone go, as when you turn it off in Settings.
        if e.settings.plan_history == Some(false) {
            saved::clear_history();
        }
        w.toast(if ok { t("Imported") } else { t("Couldn't import: your saved stops can't be changed right now") });
    });
}
