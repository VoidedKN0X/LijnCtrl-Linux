// SPDX-License-Identifier: GPL-3.0-only
//! "Export API keys" and "Import API keys" (KeysScreens.kt): the De Lijn key and the GTFS Realtime key
//! in a file with a password (data/keysfile.rs), for another device. The keys themselves are never shown.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;

use crate::data::apikey::{self, Which};
use crate::data::keysfile::{self, ApiKeys, PasswordProblem, Problem, Sealed};
use crate::data::{lock, prefs};
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::lock::Request;
use crate::ui::widgets;
use crate::ui::window::Window;

/// A page's column, with the same margins as the key pages.
fn column() -> gtk::Box {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 14);
    col.set_margin_start(20);
    col.set_margin_end(20);
    col.set_margin_top(8);
    col.set_margin_bottom(24);
    col
}

fn entry_list(entries: &[&adw::PasswordEntryRow]) -> gtk::ListBox {
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    for e in entries {
        list.append(*e);
    }
    list
}

/// A line for what went wrong, hidden until then.
fn error_label() -> gtk::Label {
    let l = widgets::text("", &["error-text"]);
    l.set_visible(false);
    l
}

fn say(l: &gtk::Label, text: &str) {
    l.set_label(text);
    l.set_visible(true);
}

fn message(p: Problem) -> &'static str {
    match p {
        Problem::NotKeysFile => t("That isn't a LijnCtrl file with API keys"),
        Problem::TooNew => t("This file was made by a newer LijnCtrl. Update the app first."),
        Problem::Damaged => t("This file is damaged or incomplete. Export your keys again on the other device."),
        Problem::WrongPassword => t("Wrong password. Nothing was changed."),
    }
}

fn name(w: Which) -> &'static str {
    match w {
        Which::Api => t("De Lijn API key"),
        Which::Gtfs => t("GTFS Realtime key"),
    }
}

/// The password twice, then (with the app lock on) the PIN, then where to save. The file is complete
/// before the file chooser opens, so there is nothing to write when a key can't be opened.
pub fn open_export(win: &Window) {
    let col = column();
    col.append(&widgets::text(t("Saves your keys in a file, so you don't have to look them up again for another phone or computer. The file is always encrypted with a password you choose here."), &["dim-label"]));
    let what: Vec<String> = [Which::Api, Which::Gtfs].into_iter().filter(|w| apikey::has(*w)).map(|w| format!("\n• {}", name(w))).collect();
    col.append(&widgets::text(&format!("{}{}", t("In the file:"), what.concat()), &[]));
    let password = adw::PasswordEntryRow::builder().title(t("Password for the file")).build();
    crate::ui::hint::fits(&password);
    let repeat = adw::PasswordEntryRow::builder().title(t("The same password again")).build();
    crate::ui::hint::fits(&repeat);
    col.append(&entry_list(&[&password, &repeat]));
    let rule = f("At least {a0} characters", &[("a0", &keysfile::MIN_PASSWORD)]);
    let note = widgets::text(&rule, &["dim-label", "caption"]);
    note.set_margin_start(12);
    col.append(&note);
    col.append(&widgets::text(t("Keep the file and the password apart: anyone with both can use your keys. Without the password nobody can open the file, LijnCtrl included."), &["dim-label", "caption"]));
    let error = error_label();
    col.append(&error);
    let save = widgets::cta(t("Save the file"), None, |_| {});
    save.set_sensitive(false);
    col.append(&save);
    let busy = Rc::new(Cell::new(false));

    let changed: Rc<dyn Fn()> = {
        let (password, repeat, save, note, busy) = (password.clone(), repeat.clone(), save.clone(), note.clone(), busy.clone());
        Rc::new(move || {
            save.set_sensitive(!busy.get() && !password.text().is_empty() && !repeat.text().is_empty());
            note.set_label(&rule);
            note.remove_css_class("error-text");
        })
    };
    for e in [&password, &repeat] {
        let c = changed.clone();
        e.connect_changed(move |_| c());
    }
    let working: Rc<dyn Fn(bool)> = {
        let (password, repeat, save, changed) = (password.clone(), repeat.clone(), save.clone(), changed.clone());
        Rc::new(move |on| {
            busy.set(on);
            password.set_sensitive(!on);
            repeat.set_sensitive(!on);
            save.set_label(if on { t("One moment…") } else { t("Save the file") });
            changed();
            if !on {
                save.grab_focus();
            }
        })
    };
    // The PIN was right, or there is no lock.
    let write: Rc<dyn Fn()> = {
        let (win, password, error, working) = (win.clone(), password.clone(), error.clone(), working.clone());
        Rc::new(move || {
            let Some(keys) = apikey::to_export() else {
                say(&error, t("Not all your saved API keys can be opened right now: this phone's keyring doesn't give the key to them. Nothing was exported. Try again in a moment; if this keeps happening, restart the phone."));
                return;
            };
            working(true);
            let pw = password.text().to_string();
            let (win, error, working) = (win.clone(), error.clone(), working.clone());
            rt::spawn_local(async move {
                // Slow on purpose (it makes guessing slow too), so off the main thread.
                let text = rt::run(async move { tokio::task::spawn_blocking(move || keysfile::seal(&keys, &pw)).await.ok().flatten() }).await;
                let Some(text) = text else {
                    working(false);
                    say(&error, t("Couldn't write the file. Nothing was exported."));
                    return;
                };
                // Locked while the file was being made: no file chooser over the lock.
                if lock::enabled() && !lock::is_open() {
                    working(false);
                    say(&error, t("Couldn't write the file. Nothing was exported."));
                    return;
                }
                let fd = gtk::FileDialog::builder().title(t("Export API keys")).initial_name(format!("lijnctrl-keys-{}.json", crate::time::today())).build();
                crate::ui::lock::expect_return();
                let w = win.clone();
                fd.save(Some(win.widget()), gtk::gio::Cancellable::NONE, move |r| {
                    working(false);
                    let Ok(file) = r else { return };
                    if file.path().is_some_and(|p| keysfile::write(&p, &text)) {
                        w.toast(t("API keys exported"));
                        // Not when the app locked meanwhile: the lock screen is on top then.
                        if w.nav().visible_page().and_then(|p| p.tag()).is_some_and(|t| t == "export-keys") {
                            w.pop();
                        }
                    } else {
                        say(&error, t("Couldn't write the file. Nothing was exported."));
                        w.toast(t("Couldn't write the file. Nothing was exported."));
                    }
                });
            });
        })
    };
    let next: Rc<dyn Fn()> = {
        let (win, password, repeat, save, note, error) = (win.clone(), password.clone(), repeat.clone(), save.clone(), note.clone(), error.clone());
        Rc::new(move || {
            if !save.is_sensitive() {
                return;
            }
            error.set_visible(false);
            if let Some(p) = keysfile::password_problem(&password.text(), &repeat.text()) {
                if p == PasswordProblem::Mismatch {
                    note.set_label(t("The passwords aren't the same"));
                }
                note.add_css_class("error-text");
                return;
            }
            if lock::enabled() {
                let write = write.clone();
                crate::ui::lock::pin_request(&win, Request::Confirm, move || write());
            } else {
                write();
            }
        })
    };
    {
        let next = next.clone();
        save.connect_clicked(move |_| next());
    }
    {
        let repeat = repeat.clone();
        password.connect_entry_activated(move |_| {
            repeat.grab_focus();
        });
    }
    repeat.connect_entry_activated(move |_| next());
    let (page, _) = widgets::page(t("Export API keys"), &widgets::scroll(&col));
    page.set_tag(Some("export-keys"));
    win.push(&page);
}

/// What happens to one key; None when there's nothing to say about it.
fn line(w: Which, in_file: bool) -> Option<String> {
    let n = [("a0", &name(w) as &dyn std::fmt::Display)];
    match (in_file, apikey::has(w)) {
        (true, true) => Some(f("{a0}: replaces the one saved here", &n)),
        (true, false) => Some(f("{a0}: new on this device", &n)),
        (false, true) => Some(f("{a0}: not in the file, the one saved here stays", &n)),
        (false, false) => None,
    }
}

/// Pick the file, type its password, see which keys it has and which it replaces, confirm. Also from
/// the first page, where a new device needs it (`first_start`). `done` runs after saving, with whether
/// the De Lijn key was in it; the page is still open then.
pub fn open_import(win: &Window, first_start: bool, done: impl Fn(bool) + 'static) {
    let col = column();
    col.append(&widgets::text(t("Choose the file you made with \"Export API keys\" on your other device. Then type the password you chose there."), &["dim-label"]));
    let file_error = error_label();
    col.append(&file_error);
    let password = adw::PasswordEntryRow::builder().title(t("Password of the file")).build();
    crate::ui::hint::fits(&password);
    let list = entry_list(&[&password]);
    col.append(&list);
    let error = error_label();
    col.append(&error);
    let open = widgets::cta(t("Open the file"), None, |_| {});
    col.append(&open);
    let choose = widgets::cta(t("Choose a file"), None, |_| {});
    col.append(&choose);
    let other = gtk::Button::builder().label(t("Choose another file")).css_classes(["flat"]).halign(gtk::Align::Center).build();
    crate::ui::fit::button(&other);
    col.append(&other);

    let sealed: Rc<RefCell<Option<Sealed>>> = Rc::default();
    let show: Rc<dyn Fn()> = {
        let (sealed, list, open, choose, other, password) = (sealed.clone(), list.clone(), open.clone(), choose.clone(), other.clone(), password.clone());
        Rc::new(move || {
            let have = sealed.borrow().is_some();
            for w in [list.upcast_ref::<gtk::Widget>(), open.upcast_ref(), other.upcast_ref()] {
                w.set_visible(have);
            }
            choose.set_visible(!have);
            open.set_sensitive(!password.text().is_empty());
        })
    };
    show();
    {
        let (open, error) = (open.clone(), error.clone());
        password.connect_changed(move |e| {
            open.set_sensitive(!e.text().is_empty());
            error.set_visible(false);
        });
    }
    let working: Rc<dyn Fn(bool)> = {
        let (password, open, other) = (password.clone(), open.clone(), other.clone());
        Rc::new(move |on| {
            password.set_sensitive(!on);
            other.set_sensitive(!on);
            open.set_sensitive(!on && !password.text().is_empty());
            open.set_label(if on { t("One moment…") } else { t("Open the file") });
        })
    };
    let pick: Rc<dyn Fn()> = {
        let (win, sealed, show, password, error, file_error) = (win.clone(), sealed.clone(), show.clone(), password.clone(), error.clone(), file_error.clone());
        Rc::new(move || {
            let fd = gtk::FileDialog::builder().title(t("Import API keys")).build();
            crate::ui::lock::expect_return();
            let (sealed, show, password, error, file_error) = (sealed.clone(), show.clone(), password.clone(), error.clone(), file_error.clone());
            fd.open(Some(win.widget()), gtk::gio::Cancellable::NONE, move |r| {
                let Ok(file) = r else { return };
                let read = file.path().ok_or(Problem::NotKeysFile).and_then(|p| keysfile::read(&p));
                password.set_text("");
                error.set_visible(false);
                file_error.set_visible(false);
                if let Err(p) = &read {
                    say(&file_error, message(*p));
                }
                sealed.replace(read.ok());
                show();
                password.grab_focus();
            });
        })
    };
    for b in [&choose, &other] {
        let pick = pick.clone();
        b.connect_clicked(move |_| pick());
    }
    let done: Rc<dyn Fn(bool)> = Rc::new(done);
    let save: Rc<dyn Fn(ApiKeys)> = {
        let (win, working, error, password) = (win.clone(), working.clone(), error.clone(), password.clone());
        Rc::new(move |keys: ApiKeys| {
            working(true);
            let api = keys.api_key.is_some();
            let (win, working, error, password, done) = (win.clone(), working.clone(), error.clone(), password.clone(), done.clone());
            rt::spawn_local(async move {
                // Off the main thread: a keyring that doesn't answer is waited for.
                let ok = rt::run(async move { tokio::task::spawn_blocking(move || apikey::set_all(keys)).await.unwrap_or(false) }).await;
                working(false);
                if !ok {
                    say(&error, t("Couldn't save the keys. Nothing was changed."));
                    return;
                }
                apikey::forget_copies();
                if !crate::alerts::all_alerts().is_empty() || crate::alerts::guide_running() {
                    apikey::keep_copies();
                }
                password.set_text("");
                win.toast(t("API keys imported"));
                done(api);
            });
        })
    };
    let unlock: Rc<dyn Fn()> = {
        let (win, sealed, password, open, error) = (win.clone(), sealed.clone(), password.clone(), open.clone(), error.clone());
        Rc::new(move || {
            let Some(file) = sealed.borrow().clone() else { return };
            if !open.is_sensitive() {
                return;
            }
            error.set_visible(false);
            working(true);
            let pw = password.text().to_string();
            let (win, working, error, save, password) = (win.clone(), working.clone(), error.clone(), save.clone(), password.clone());
            rt::spawn_local(async move {
                let r = rt::run(async move { tokio::task::spawn_blocking(move || keysfile::open(&file, &pw)).await.unwrap_or(Err(Problem::Damaged)) }).await;
                working(false);
                // It lost the focus while it waited, and Enter would go to the Back button.
                password.grab_focus();
                let keys = match r {
                    Ok(k) => k,
                    Err(p) => return say(&error, message(p)),
                };
                let mut body: Vec<String> = [line(Which::Api, keys.api_key.is_some()), line(Which::Gtfs, keys.gtfs_key.is_some())].into_iter().flatten().collect();
                if first_start && keys.api_key.is_none() {
                    body.push(t("There is no De Lijn API key in this file. You still have to fill that one in.").into());
                }
                widgets::confirm(&win, t("Import these keys?"), Some(&body.join("\n\n")), t("Import"), false, move || save(keys.clone()));
            });
        })
    };
    {
        let unlock = unlock.clone();
        open.connect_clicked(move |_| unlock());
    }
    password.connect_entry_activated(move |_| unlock());
    let (page, _) = widgets::page(t("Import API keys"), &widgets::scroll(&col));
    page.set_tag(Some("import-keys"));
    win.push(&page);
}

/// On the first page: the keys from another device instead of looking them up again. `transitous` is
/// that page's switch when it was touched.
pub fn first_start_card(win: &Window, transitous: Rc<Cell<Option<bool>>>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 12);
    b.set_margin_start(20);
    b.set_margin_end(20);
    b.set_margin_top(18);
    b.set_margin_bottom(18);
    b.append(&widgets::text(t("Already using LijnCtrl on another device? Export your API keys there, in Settings, and import them here."), &[]));
    let w = win.clone();
    let button = widgets::secondary(t("Import from a file"), Some("document-open-symbolic"), move |_| {
        let (w2, transitous) = (w.clone(), transitous.clone());
        open_import(&w, true, move |api| {
            if !api {
                w2.pop();
                return;
            }
            // Nobody may have seen that switch yet: it only counts when it was touched. Otherwise it
            // stays off until asked for.
            if let Some(on) = transitous.get() {
                prefs::update(|p| p.use_transitous = on);
            }
            w2.show_root();
        });
    });
    button.set_halign(gtk::Align::Start);
    widgets::wrapping(&button);
    b.append(&button);
    widgets::card(&b, false)
}
