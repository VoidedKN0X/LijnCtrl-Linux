// SPDX-License-Identifier: GPL-3.0-only
//! The leave reminders (LeaveRemindersScreen.kt): for each way between Home and Work, on or off, the
//! time, and the days of the week. Opened from the Plan tab once both places are saved.

use adw::prelude::*;

use crate::data::{prefs, saved};
use crate::i18n::t;
use crate::leave::{self, LeaveReminder};
use crate::time;
use crate::ui::widgets::{self, Group};
use crate::ui::window::Window;

fn current(to_work: bool) -> LeaveReminder {
    leave::for_direction(&saved::read(|d| d.reminders.clone()).unwrap_or_default(), to_work)
}

fn change(win: &Window, to_work: bool, f: impl FnOnce(&mut LeaveReminder)) -> LeaveReminder {
    let mut r = current(to_work);
    f(&mut r);
    let next = r.clone();
    if !saved::update(|d| d.reminders = leave::with(&d.reminders, next)) {
        win.toast(t("Couldn't save"));
    }
    current(to_work)
}

pub fn open(win: &Window) {
    let (Some(home), Some(work)) = (saved::place(saved::Slot::Home), saved::place(saved::Slot::Work)) else { return };
    let body = widgets::column();
    let (page, _) = widgets::page(t("Leave reminders"), &widgets::scroll(&body));
    for to_work in [true, false] {
        let (a, b) = if to_work { (&home, &work) } else { (&work, &home) };
        let r = current(to_work);
        let g = Group::new(Some(if to_work { t("Home → Work") } else { t("Work → Home") }));
        let w = win.clone();
        g.add(&widgets::switch_row(t("Remind me to leave"), Some(&format!("{} → {}", a.name, b.name)), Some("lijn-bell-symbolic"), r.enabled, move |on| {
            change(&w, to_work, |r| r.enabled = on);
        }));

        let time_row = widgets::row(t("Time"), None, Some("preferences-system-time-symbolic"));
        let clock = gtk::Label::builder().label(r.clock()).css_classes(["numeric"]).build();
        time_row.add_suffix(&clock);
        time_row.set_activatable(true);
        let w = win.clone();
        time_row.connect_activated(move |_| {
            let (h, m) = current(to_work).hour_minute();
            let (w2, clock) = (w.clone(), clock.clone());
            crate::ui::plan::clock_dialog(&w, h, m, move |h, m| {
                let r = change(&w2, to_work, |r| r.minute_of_day = (h * 60 + m) as i64);
                clock.set_label(&r.clock());
            });
        });
        g.add(&time_row);
        g.add(&days_row(win, to_work, &r.days));
        if !to_work {
            g.set_footer(Some(t("On these days, at this time, LijnCtrl reminds you to leave. It works without a connection. With Transitous on, the reminder also names the first departure: Home and Work are then sent to Transitous at that moment, as when you plan the route yourself.\n\nIf the phone is asleep at that time, the reminder comes when it wakes, up to an hour late.")));
        }
        body.append(&g.root);
    }
    if !prefs::load().run_in_background {
        // Without it nothing comes while LijnCtrl is closed: it can be turned on right here.
        let g = Group::new(None);
        g.add(&crate::ui::settings::background_row(false));
        body.append(&g.root);
    }
    win.push(&page);
}

/// Monday to Sunday as seven round toggles, each named in full for screen readers.
fn days_row(win: &Window, to_work: bool, days: &[u32]) -> gtk::ListBoxRow {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let row = gtk::Box::builder().homogeneous(true).margin_start(8).margin_end(8).margin_top(6).margin_bottom(6).build();
    let none = gtk::Label::builder().label(t("Choose at least one day.")).xalign(0.0).wrap(true).margin_start(16).margin_end(16).margin_bottom(10).css_classes(["error-text", "caption"]).visible(days.is_empty()).build();
    for day in 1..=7u32 {
        let name = time::weekday_long(day - 1);
        let letter = gtk::Label::builder().label(&name[..1]).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
        let b = gtk::ToggleButton::builder().child(&letter).active(days.contains(&day)).halign(gtk::Align::Center).css_classes(["day-toggle"]).build();
        b.update_property(&[gtk::accessible::Property::Label(name)]);
        let (w, none) = (win.clone(), none.clone());
        b.connect_toggled(move |b| {
            widgets::haptic(if b.is_active() { crate::haptic::ON } else { crate::haptic::OFF });
            let r = change(&w, to_work, |r| {
                r.days.retain(|d| *d != day);
                if b.is_active() {
                    r.days.push(day);
                    r.days.sort();
                }
            });
            none.set_visible(r.days.is_empty());
        });
        row.append(&b);
    }
    col.append(&row);
    col.append(&none);
    gtk::ListBoxRow::builder().activatable(false).focusable(false).child(&col).build()
}
