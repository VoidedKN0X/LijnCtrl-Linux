// SPDX-License-Identifier: GPL-3.0-only
//! Ctrl building blocks shared by every screen (Ui.kt, Ctrl.kt, Cards.kt): pages with a header,
//! groups of rows with a label and footer, switches, choices, confirmations, empty and error states,
//! chips, progress bars and the server chips.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::i18n::t;
use crate::ui::window::Window;

/// Space under a tab's content for the floating tab bar.
pub const BOTTOM_CLEARANCE: i32 = 92;

// ---------------------------------------------------------------- pages

/// A pushed screen: Android's ScreenTopBar (a 44 square back button with a thin edge, then the title
/// on the left in the system font, 20 semibold, actions on the right), `content` below (put it in
/// [scroll] yourself when it should scroll). The title follows the page's title. Returns the page and
/// its header (for actions: pack_end).
pub fn page(title: &str, content: &impl IsA<gtk::Widget>) -> (adw::NavigationPage, adw::HeaderBar) {
    let header = adw::HeaderBar::builder().show_back_button(false).show_start_title_buttons(false).show_end_title_buttons(false).css_classes(["ctrl-backbar"]).build();
    header.set_title_widget(Some(&gtk::Box::new(gtk::Orientation::Horizontal, 0)));
    let back = gtk::Button::builder().icon_name("go-previous-symbolic").tooltip_text(t("Back")).css_classes(["square-button"]).valign(gtk::Align::Center).action_name("navigation.pop").build();
    header.pack_start(&back);
    let tl = gtk::Label::builder().label(title).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).natural_wrap_mode(gtk::NaturalWrapMode::None).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).valign(gtk::Align::Center).css_classes(["back-title"]).build();
    header.pack_start(&super::title_slot::Slot::around(&tl));
    title_fits(&header, &tl);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(content));
    let page = adw::NavigationPage::builder().title(if title.is_empty() { "LijnCtrl" } else { title }).child(&tv).build();
    // Pages that learn their title later (a stop's name) set it on the page.
    page.connect_title_notify(move |p| tl.set_label(&p.title()));
    (page, header)
}

/// A light tick through feedbackd, like Android's haptic feedback (switches, tabs, the PIN pad).
pub fn haptic(event: &'static str) {
    crate::haptic::haptic(crate::app_id(), event);
}

/// A vertical box in a scrolled, width-clamped column (the usual screen body).
pub fn scroll(body: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let clamp = adw::Clamp::builder().maximum_size(720).tightening_threshold(560).child(body).build();
    gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&clamp).build()
}

/// A vertical box for a screen body, with the usual bottom padding.
pub fn column() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.set_margin_bottom(24);
    b
}

/// Big tab title ("Movies").
pub fn tab_title(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).css_classes(["tab-title"]).ellipsize(gtk::pango::EllipsizeMode::End).build()
}

/// A section label (CtrlLabel): small, in the muted colour.
pub fn label(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).css_classes(["ctrl-label"]).ellipsize(gtk::pango::EllipsizeMode::End).build()
}

// ---------------------------------------------------------------- groups and rows

/// A group of rows: optional label above, a rounded list, optional footer below.
#[derive(Clone)]
pub struct Group {
    pub root: gtk::Box,
    pub list: gtk::ListBox,
    footer: gtk::Label,
}

impl Group {
    pub fn new(title: Option<&str>) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        // CtrlLabel: upper case, in the muted tone, 16 in from the card's edge.
        let title_l = label(title.unwrap_or(""));
        title_l.add_css_class("group-title");
        title_l.set_visible(title.is_some());
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
        list.add_css_class("group-body");
        let footer = gtk::Label::builder().wrap(true).xalign(0.0).css_classes(["group-footer"]).visible(false).build();
        root.append(&title_l);
        root.append(&list);
        root.append(&footer);
        root.set_margin_top(if title.is_some() { 0 } else { 10 });
        Self { root, list, footer }
    }
    pub fn with_footer(self, text: &str) -> Self {
        self.set_footer(Some(text));
        self
    }
    pub fn set_footer(&self, text: Option<&str>) {
        self.footer.set_label(text.unwrap_or(""));
        self.footer.set_visible(text.is_some_and(|t| !t.is_empty()));
    }
    /// Adds a row (any widget).
    pub fn add(&self, w: &impl IsA<gtk::Widget>) {
        self.list.append(w);
    }
}

/// A row's icon in its small rounded tile (GroupRow: 36, corners 12, icon 18, the raised tone).
pub fn row_tile(name: &str) -> gtk::Image {
    let i = gtk::Image::from_icon_name(name);
    i.add_css_class("row-tile");
    i.set_valign(gtk::Align::Center);
    i
}

fn prefix_icon(row: &adw::ActionRow, icon: Option<&str>) {
    if let Some(i) = icon {
        row.add_prefix(&row_tile(i));
    }
}

/// A row with a title and optional subtitle and icon. Not tappable.
pub fn row(title: &str, subtitle: Option<&str>, icon: Option<&str>) -> adw::ActionRow {
    let r = adw::ActionRow::builder().title(glib::markup_escape_text(title)).build();
    if let Some(s) = subtitle.filter(|s| !s.is_empty()) {
        r.set_subtitle(&glib::markup_escape_text(s));
    }
    r.set_subtitle_lines(4);
    prefix_icon(&r, icon);
    r
}

/// A tappable row with a chevron.
pub fn nav_row(title: &str, subtitle: Option<&str>, icon: Option<&str>, on: impl Fn() + 'static) -> adw::ActionRow {
    let r = row(title, subtitle, icon);
    r.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    r.set_activatable(true);
    r.connect_activated(move |_| on());
    r
}

/// A tappable row without a chevron.
pub fn button_row(title: &str, subtitle: Option<&str>, icon: Option<&str>, on: impl Fn() + 'static) -> adw::ActionRow {
    let r = row(title, subtitle, icon);
    r.set_activatable(true);
    r.connect_activated(move |_| on());
    r
}

/// A switch row; `on` gets the new value when you flip it.
pub fn switch_row(title: &str, subtitle: Option<&str>, icon: Option<&str>, active: bool, on: impl Fn(bool) + 'static) -> adw::SwitchRow {
    let r = adw::SwitchRow::builder().title(glib::markup_escape_text(title)).active(active).build();
    if let Some(s) = subtitle.filter(|s| !s.is_empty()) {
        r.set_subtitle(&glib::markup_escape_text(s));
    }
    if let Some(i) = icon {
        r.add_prefix(&row_tile(i));
    }
    r.connect_active_notify(move |r| {
        // A light tick when flipped, like the system switches (islandToggle).
        haptic(if r.is_active() { crate::haptic::ON } else { crate::haptic::OFF });
        on(r.is_active())
    });
    r
}

/// A row showing the current choice; tapping it opens [choose].
pub fn choice_row<T: Clone + PartialEq + 'static>(win: &Window, title: &str, icon: Option<&str>, options: Vec<(T, String)>, selected: T, on: impl Fn(T) + 'static) -> adw::ActionRow {
    let current = options.iter().find(|(v, _)| *v == selected).map(|(_, l)| l.clone()).unwrap_or_default();
    let r = row(title, Some(&current), icon);
    r.add_suffix(&gtk::Image::from_icon_name("pan-down-symbolic"));
    r.set_activatable(true);
    let state = Rc::new(RefCell::new(selected));
    let on = Rc::new(on);
    let (w, t2) = (win.clone(), title.to_string());
    r.connect_activated(move |row| {
        let (row, state, on, options) = (row.clone(), state.clone(), on.clone(), options.clone());
        let sel = state.borrow().clone();
        choose(&w, &t2, None, options.clone(), Some(sel), move |v| {
            row.set_subtitle(&glib::markup_escape_text(&options.iter().find(|(x, _)| *x == v).map(|(_, l)| l.clone()).unwrap_or_default()));
            state.replace(v.clone());
            on(v);
        });
    });
    r
}

// ---------------------------------------------------------------- dialogs

/// A bottom sheet / dialog listing `options`; the chosen one goes to `on` (ChoiceSheet).
pub fn choose<T: Clone + PartialEq + 'static>(win: &Window, title: &str, body: Option<&str>, options: Vec<(T, String)>, selected: Option<T>, on: impl Fn(T) + 'static) {
    let d = adw::Dialog::builder().title(title).content_width(420).build();
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let on = Rc::new(on);
    let mut group: Option<gtk::CheckButton> = None;
    for (v, l) in options {
        let r = adw::ActionRow::builder().title(glib::markup_escape_text(&l)).activatable(true).build();
        let check = gtk::CheckButton::new();
        if let Some(g) = &group {
            check.set_group(Some(g));
        } else {
            group = Some(check.clone());
        }
        check.set_active(selected.as_ref() == Some(&v));
        check.set_can_target(false);
        r.add_prefix(&check);
        let (d, on) = (d.clone(), on.clone());
        r.connect_activated(move |_| {
            d.close();
            on(v.clone());
        });
        list.append(&r);
    }
    let body_box = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body_box.set_margin_start(12);
    body_box.set_margin_end(12);
    body_box.set_margin_bottom(18);
    if let Some(b) = body {
        body_box.append(&gtk::Label::builder().label(b).wrap(true).xalign(0.0).css_classes(["dim-label"]).build());
    }
    body_box.append(&list);
    let sc = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(560).child(&body_box).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&sc));
    d.set_child(Some(&tv));
    d.present(Some(win.widget()));
}

/// The buttons of a question show their whole text, on two lines when it's long in large text.
fn whole_buttons(w: &gtk::Widget) {
    if let Some(l) = w.downcast_ref::<gtk::Button>().and_then(|b| b.child()).and_downcast::<gtk::Label>() {
        l.set_ellipsize(gtk::pango::EllipsizeMode::None);
        l.set_wrap(true);
        l.set_justify(gtk::Justification::Center);
        // (The dialog counts with one line: the room for a second one is asked for when its width is known.)
        l.add_tick_callback(|l, _| {
            if l.width() == 0 {
                return gtk::glib::ControlFlow::Continue;
            }
            l.set_height_request(l.measure(gtk::Orientation::Vertical, l.width()).1);
            gtk::glib::ControlFlow::Break
        });
        return;
    }
    let mut c = w.first_child();
    while let Some(ch) = c {
        whole_buttons(&ch);
        c = ch.next_sibling();
    }
}

/// Asks before doing something. `destructive` paints the confirm button red.
pub fn confirm(win: &Window, title: &str, body: Option<&str>, confirm_label: &str, destructive: bool, on: impl Fn() + 'static) {
    let d = adw::AlertDialog::new(Some(title), body);
    d.add_responses(&[("cancel", t("Cancel")), ("ok", confirm_label)]);
    d.connect_map(|d| whole_buttons(d.upcast_ref()));
    d.set_response_appearance("ok", if destructive { adw::ResponseAppearance::Destructive } else { adw::ResponseAppearance::Suggested });
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    d.connect_response(None, move |_, r| {
        if r == "ok" {
            on();
        }
    });
    d.present(Some(win.widget()));
}

/// Asks for a line of text.
pub fn prompt(win: &Window, title: &str, body: Option<&str>, initial: &str, placeholder: &str, confirm_label: &str, purpose: gtk::InputPurpose, on: impl Fn(String) + 'static) {
    let d = adw::AlertDialog::new(Some(title), body);
    let e = gtk::Entry::builder().text(initial).placeholder_text(placeholder).input_purpose(purpose).activates_default(true).build();
    crate::ui::hint::fits(&e);
    e.update_property(&[gtk::accessible::Property::Label(title)]);
    d.set_extra_child(Some(&e));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", confirm_label)]);
    d.connect_map(|d| whole_buttons(d.upcast_ref()));
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    let e2 = e.clone();
    d.connect_response(None, move |_, r| {
        if r == "ok" {
            on(e2.text().to_string());
        }
    });
    d.present(Some(win.widget()));
    e.grab_focus();
}

// ---------------------------------------------------------------- states

/// A centred message with an icon and optional button (MessageView).
pub fn empty(icon: &str, title: &str, body: Option<&str>) -> adw::StatusPage {
    let s = adw::StatusPage::builder().icon_name(icon).title(title).build();
    if let Some(b) = body {
        s.set_description(Some(&glib::markup_escape_text(b)));
    }
    s.add_css_class("compact");
    // As tall as its text in a page that scrolls: it scrolls by itself, so there it would shrink to its icon when there is
    // little height.
    s.connect_realize(|s| {
        let page = s.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>();
        if let (Some(p), Some(inner)) = (page, s.first_child().and_downcast::<gtk::ScrolledWindow>()) {
            if p.vscrollbar_policy() != gtk::PolicyType::Never {
                inner.set_vscrollbar_policy(gtk::PolicyType::Never);
            }
        }
    });
    s
}

pub fn empty_with_button(icon: &str, title: &str, body: Option<&str>, button: &str, on: impl Fn() + 'static) -> adw::StatusPage {
    let s = empty(icon, title, body);
    let b = gtk::Button::builder().halign(gtk::Align::Center).css_classes(["pill", "suggested-action"]).build();
    // Wraps with large text instead of widening the screen.
    b.set_child(Some(&gtk::Label::builder().label(button).wrap(true).justify(gtk::Justification::Center).build()));
    b.connect_clicked(move |_| on());
    s.set_child(Some(&b));
    s
}

pub fn loading() -> gtk::Widget {
    let s = adw::Spinner::new();
    s.set_size_request(40, 40);
    s.set_halign(gtk::Align::Center);
    s.set_valign(gtk::Align::Center);
    s.set_vexpand(true);
    s.set_margin_top(40);
    s.set_margin_bottom(40);
    s.upcast()
}

// ---------------------------------------------------------------- small pieces

/// A wrapped body text label.
pub fn text(s: &str, css: &[&str]) -> gtk::Label {
    let l = gtk::Label::builder().label(s).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).build();
    for c in css {
        l.add_css_class(c);
    }
    l
}

/// The main call to action: accent fill, 52px tall.
pub fn cta(label: &str, icon: Option<&str>, on: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let b = gtk::Button::builder().css_classes(["cta"]).build();
    match icon {
        Some(i) => b.set_child(Some(&adw::ButtonContent::builder().label(label).icon_name(i).build())),
        None => b.set_label(label),
    }
    crate::ui::fit::button(&b);
    b.connect_clicked(on);
    b
}

/// A header button with an icon and a tooltip.
pub fn icon_button(icon: &str, tooltip: &str, on: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let b = gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).css_classes(["flat"]).build();
    b.connect_clicked(on);
    b
}

/// A row of toggle chips, one per item, exactly one checked (server chips, filter chips).
pub fn chips<T: Clone + PartialEq + 'static>(items: Vec<(T, String)>, selected: Option<T>, on: impl Fn(T) + 'static) -> gtk::ScrolledWindow {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    b.add_css_class("filter-chips");
    b.set_margin_start(14);
    b.set_margin_end(14);
    b.set_margin_top(4);
    b.set_margin_bottom(6);
    let on = Rc::new(on);
    let mut first: Option<gtk::ToggleButton> = None;
    for (v, l) in items {
        let tb = gtk::ToggleButton::builder().label(l).build();
        if let Some(f) = &first {
            tb.set_group(Some(f));
        } else {
            first = Some(tb.clone());
        }
        tb.set_active(selected.as_ref() == Some(&v));
        let on = on.clone();
        tb.connect_toggled(move |tb| {
            if tb.is_active() {
                on(v.clone());
            }
        });
        b.append(&tb);
    }
    gtk::ScrolledWindow::builder().vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::Automatic).child(&b).build()
}

/// Copies `text` to the clipboard and says so.
pub fn copy(win: &Window, text: &str) {
    win.widget().clipboard().set_text(text);
    win.toast(t("Copied"));
}

/// Opens a web link in the browser.
pub fn open_url(win: &Window, url: &str) {
    crate::ui::lock::expect_return();
    let launcher = gtk::UriLauncher::new(url);
    launcher.launch(Some(win.widget()), gtk::gio::Cancellable::NONE, |_| {});
}

// ---------------------------------------------------------------- LijnCtrl pieces

/// Removes every child of a box.
pub fn clear(b: &gtk::Box) {
    // The button that was tapped last has the focus. Going with it, the focus went to the first button
    // of the page, and the page jumped up to that one.
    if let Some(root) = b.root().filter(|r| r.focus().is_some_and(|w| w.is_ancestor(b))) {
        root.set_focus(None::<&gtk::Widget>);
    }
    while let Some(c) = b.first_child() {
        b.remove(&c);
        crate::ui::release::removed(&c);
    }
}

/// A whole row you can tap (any content), flat, full width.
pub fn row_button(child: &impl IsA<gtk::Widget>, on: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::builder().child(child).css_classes(["flat", "row-button"]).hexpand(true).build();
    // A button takes the tap on its way in, so before a button inside it: its turn comes after.
    for c in b.observe_controllers().iter::<gtk::glib::Object>().flatten() {
        if let Ok(g) = c.downcast::<gtk::GestureClick>() {
            g.set_propagation_phase(gtk::PropagationPhase::Bubble);
        }
    }
    b.connect_clicked(move |_| on());
    b
}

/// A rounded Ctrl card (surface fill, hairline border) holding `child`.
pub fn card(child: &impl IsA<gtk::Widget>, padded: bool) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.add_css_class("ctrl-card");
    if padded {
        b.add_css_class("pad");
    }
    b.set_overflow(gtk::Overflow::Hidden);
    b.append(child);
    b
}

/// A 44px square button (refresh, close, map): surface fill and a hairline border.
pub fn square_button(icon: &str, tooltip: &str, on: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let b = gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).css_classes(["square-button"]).valign(gtk::Align::Center).build();
    b.connect_clicked(on);
    b
}

/// An outlined secondary button with an optional icon.
pub fn secondary(label: &str, icon: Option<&str>, on: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let b = gtk::Button::builder().css_classes(["secondary"]).build();
    match icon {
        Some(i) => b.set_child(Some(&adw::ButtonContent::builder().can_shrink(true).label(label).icon_name(i).build())),
        None => b.set_label(label),
    }
    b.connect_clicked(on);
    b
}

/// The words of this button take a second line in large text, instead of being cut or making the page wider than the screen.
pub fn wrapping(b: &gtk::Button) {
    if let Some(c) = b.child().and_downcast::<adw::ButtonContent>() {
        // (Shrinking cuts the words on one line.)
        c.set_can_shrink(false);
    }
    if let Some(l) = b.child().and_downcast::<gtk::Label>() {
        l.set_justify(gtk::Justification::Center);
    }
    super::fit::button(b);
}

/// A thin divider line.
pub fn divider() -> gtk::Box {
    gtk::Box::builder().css_classes(["divider"]).margin_start(16).margin_end(16).build()
}

/// A muted section title ("Towns", "Lines").
pub fn section_title(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).natural_wrap_mode(gtk::NaturalWrapMode::None).css_classes(["section-title"]).build()
}

/// Calls `tick` every `every` seconds while `owner` is on screen (and once when it comes back after
/// longer), until `owner` is gone. The departure boards refresh this way only while you look at them.
pub fn every(owner: &impl IsA<gtk::Widget>, every: u32, tick: impl Fn() + 'static) {
    let weak = owner.upcast_ref::<gtk::Widget>().downgrade();
    let tick = Rc::new(tick);
    // The timer holds the tick only weakly (the owner keeps it), or the tick, holding the owner's
    // screen, would keep it and itself running for ever after the screen closed.
    let weak_tick = crate::ui::release::tie(owner, tick.clone());
    let last = Rc::new(std::cell::Cell::new(crate::time::now()));
    {
        let (tick, last) = (Rc::downgrade(&tick), last.clone());
        // Also when LijnCtrl comes back in front of another app (the window was suspended: nothing
        // was fetched meanwhile). The window is known once the owner is on screen.
        let hooked = std::cell::Cell::new(false);
        owner.upcast_ref::<gtk::Widget>().connect_map(move |o| {
            if !hooked.replace(true) {
                if let Some(win) = o.root().and_downcast::<gtk::Window>() {
                    let (tick, last, weak) = (tick.clone(), last.clone(), o.downgrade());
                    let id = win.connect_suspended_notify(move |x| {
                        let (Some(tick), Some(o)) = (tick.upgrade(), weak.upgrade()) else { return };
                        if !x.is_suspended() && o.is_mapped() && !crate::data::lock::enabled_and_locked() && crate::time::now() - last.get() >= every as i64 {
                            last.set(crate::time::now());
                            tick();
                        }
                    });
                    // The handler goes with the owner.
                    let (ww, id) = (win.downgrade(), std::cell::RefCell::new(Some(id)));
                    o.connect_destroy(move |_| {
                        if let (Some(w), Some(id)) = (ww.upgrade(), id.take()) {
                            w.disconnect(id);
                        }
                    });
                }
            }
            let Some(tick) = tick.upgrade() else { return };
            if crate::time::now() - last.get() >= every as i64 {
                last.set(crate::time::now());
                tick();
            }
        });
    }
    drop(tick);
    glib::timeout_add_seconds_local(every, move || {
        let (Some(w), Some(tick)) = (weak.upgrade(), weak_tick.upgrade()) else { return glib::ControlFlow::Break };
        // On screen: mapped, and the window not behind another app or on a locked phone (suspended).
        let visible = w.is_mapped() && w.root().and_downcast::<gtk::Window>().is_some_and(|r| r.is_visible() && !r.is_suspended());
        if visible && !crate::data::lock::enabled_and_locked() {
            last.set(crate::time::now());
            tick();
        }
        glib::ControlFlow::Continue
    });
}

/// A scrolled box (no clamp) for lists that fill the screen.
pub fn scroll_plain(body: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(body).build()
}

/// A ⋮ menu: each item is (label, destructive, action).
pub fn menu_button(items: Vec<(String, bool, Rc<dyn Fn()>)>) -> gtk::MenuButton {
    let pop = menu_popover(items);
    gtk::MenuButton::builder().icon_name("view-more-symbolic").popover(&pop).css_classes(["flat"]).valign(gtk::Align::Center).tooltip_text(t("More")).build()
}

/// A menu's text at large text: broken in two near the middle when it would run past the screen's edge
/// ("Aus Haltestellen entfernen"). Not with a wrapping label: a popover with one that really wraps doesn't open.
fn two_lines(s: &str) -> String {
    let fits = 40.0 * 98304.0 / gtk::Settings::default().map_or(98304, |s| s.gtk_xft_dpi()).max(98304) as f64;
    let half = s.len() / 2;
    match s.match_indices(' ').map(|(i, _)| i).min_by_key(|i| i.abs_diff(half)) {
        Some(i) if s.chars().count() as f64 > fits => format!("{}\n{}", &s[..i], &s[i + 1..]),
        _ => s.to_string(),
    }
}

thread_local! {
    static MENU: std::cell::RefCell<glib::WeakRef<gtk::Popover>> = std::cell::RefCell::new(glib::WeakRef::new());
    static AFTER_MENU: std::cell::RefCell<Vec<std::rc::Weak<dyn Fn()>>> = const { std::cell::RefCell::new(vec![]) };
    static PRESSED: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

/// Sees when a finger or a mouse button goes down on the window and up again, and takes nothing.
pub fn watch_press(win: &impl IsA<gtk::Widget>) {
    use gtk::gdk::EventType::*;
    let c = gtk::EventControllerLegacy::new();
    c.set_propagation_phase(gtk::PropagationPhase::Capture);
    c.connect_event(|_, e| {
        match e.event_type() {
            ButtonPress | TouchBegin => PRESSED.set(Some(std::time::Instant::now())),
            ButtonRelease | TouchEnd | TouchCancel => {
                PRESSED.set(None);
                draw_waiting();
            }
            _ => {}
        }
        glib::Propagation::Proceed
    });
    win.add_controller(c);
}

/// What waited for the menu or the finger, once the click itself is dealt with.
fn draw_waiting() {
    glib::idle_add_local_once(|| {
        for draw in AFTER_MENU.with(|l| l.take()) {
            if let Some(draw) = draw.upgrade() {
                after_menu(&draw);
            }
        }
    });
}

/// `draw` as [after_menu] runs it.
pub fn gently(draw: Rc<dyn Fn()>) -> Rc<dyn Fn()> {
    Rc::new(move || after_menu(&draw))
}

/// Runs `draw`, which makes a page's cards anew: now, or as soon as the open menu is gone and no finger is down.
/// (The menu would go with its card, and so would the button under the finger: that tap did nothing.)
pub fn after_menu(draw: &Rc<dyn Fn()>) {
    // (Asked of the menu itself: nothing that could stay set when it goes with its page or under the lock.)
    // (A finger that never went up, as far as the window saw, doesn't hold the page for longer than 15 s.)
    let pressed = PRESSED.get().is_some_and(|t| t.elapsed().as_secs() < 15);
    if !pressed && !MENU.with(|m| m.borrow().upgrade()).is_some_and(|p| p.is_visible() && p.is_mapped()) {
        return draw();
    }
    let draw = Rc::downgrade(draw);
    AFTER_MENU.with(|l| {
        let mut l = l.borrow_mut();
        if !l.iter().any(|d| d.ptr_eq(&draw)) {
            l.push(draw);
        }
    });
}

/// A popover with one flat button per item (label, destructive, action).
pub fn menu_popover(items: Vec<(String, bool, Rc<dyn Fn()>)>) -> gtk::Popover {
    let pop = gtk::Popover::new();
    pop.connect_map(|p| MENU.with(|m| m.borrow().set(Some(p))));
    pop.connect_unmap(|_| draw_waiting());
    let b = gtk::Box::new(gtk::Orientation::Vertical, 2);
    for (label, destructive, on) in items {
        let btn = gtk::Button::builder().css_classes(["flat"]).build();
        let l = gtk::Label::builder().label(two_lines(&label)).xalign(0.0).build();
        if destructive {
            l.add_css_class("error-text");
        }
        btn.set_child(Some(&l));
        let p = pop.clone();
        btn.connect_clicked(move |_| {
            p.popdown();
            on();
        });
        b.append(&btn);
    }
    pop.set_child(Some(&b));
    pop
}

/// Smaller letters when the widest word of `l` is wider than `room`.
pub fn word_fits(l: &gtk::Label, room: i32) {
    l.set_attributes(None);
    l.set_wrap_mode(gtk::pango::WrapMode::Word);
    let mut scale = 1.0;
    for _ in 0..3 {
        let word = l.measure(gtk::Orientation::Horizontal, -1).0;
        if word <= room || room <= 0 {
            break;
        }
        scale = f64::max(scale * room as f64 / word as f64 * 0.98, 0.65);
        let small = gtk::pango::AttrList::new();
        small.insert(gtk::pango::AttrFloat::new_scale(scale));
        l.set_attributes(Some(&small));
    }
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
}

/// The name in the tab bar's pill: smaller letters when the bar, with the icons beside it, would be wider than the window.
pub fn tab_fits(bar: &gtk::Box, name: &gtk::Label) {
    let bar = bar.downgrade();
    crate::ui::fit::when_sized(name, move |l, width| {
        let Some(bar) = bar.upgrade() else { return };
        l.set_attributes(None);
        l.set_ellipsize(gtk::pango::EllipsizeMode::None);
        let wide = |w: &gtk::Widget| w.measure(gtk::Orientation::Horizontal, -1).0;
        word_fits(l, width - 16 - (wide(bar.upcast_ref()) - wide(l.upcast_ref())));
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    });
}

/// A title that needs more than two lines beside the bar's buttons gets a little smaller, or more lines.
fn title_fits(hb: &adw::HeaderBar, title: &gtk::Label) {
    let fit = {
        let hb = hb.downgrade();
        move |l: &gtk::Label, width: i32| {
            let Some(hb) = hb.upgrade() else { return };
            let least = |w: &gtk::Widget| w.measure(gtk::Orientation::Horizontal, -1).0;
            let room = width - (least(hb.upcast_ref()) - least(l.upcast_ref())) - 2;
            let smaller = |scale: f64| {
                let a = gtk::pango::AttrList::new();
                if scale < 1.0 {
                    a.insert(gtk::pango::AttrFloat::new_scale(scale));
                }
                a
            };
            let two_lines = |scale: f64, mode: gtk::pango::WrapMode| {
                let p = l.create_pango_layout(Some(l.text().as_str()));
                p.set_attributes(Some(&smaller(scale)));
                p.set_wrap(mode);
                p.set_width(room * gtk::pango::SCALE);
                p.line_count() <= 2 && p.pixel_size().0 <= room
            };
            // (With its words whole if that's possible.)
            let sizes = [1.0, 0.9, 0.8, 0.72];
            let fits = [gtk::pango::WrapMode::Word, gtk::pango::WrapMode::WordChar].into_iter().find_map(|mode| sizes.into_iter().find(|s| two_lines(*s, mode)));
            l.set_attributes(Some(&smaller(fits.unwrap_or(0.8))));
            l.set_lines(if fits.is_some() { 2 } else { 6 });
        }
    };
    let fit = std::rc::Rc::new(fit);
    let f = fit.clone();
    title.connect_label_notify(move |l| {
        if let Some(width) = l.root().map(|r| r.width()).filter(|w| *w > 0) {
            f(l, width);
        }
    });
    super::fit::when_sized(title, move |l, width| fit(l, width));
}
