// SPDX-License-Identifier: GPL-3.0-only
//! Stops, Nearby, Plan and Search on the floating tab bar; the profile picture at the top right opens
//! You (AppRoot.kt, TabTitle in Ui.kt).

use std::cell::RefCell;

use adw::prelude::*;

use crate::i18n::t;
use crate::ui::window::Window;

thread_local! {
    /// A launch request (Go home / Go to work) waiting for the tabs to be shown.
    static PENDING: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The profile picture, top right on every tab: a 44px square with a round accent badge while the key is set.
fn avatar(win: &Window) -> gtk::Widget {
    let b = gtk::Button::builder().icon_name("lijn-person-symbolic").tooltip_text(t("You")).css_classes(["square-button"]).valign(gtk::Align::Center).build();
    let w = win.clone();
    b.connect_clicked(move |_| crate::ui::you::open(&w));
    let o = gtk::Overlay::new();
    o.set_child(Some(&b));
    let badge = gtk::Box::builder().css_classes(["avatar-badge"]).halign(gtk::Align::End).valign(gtk::Align::End).can_target(false).build();
    badge.set_visible(crate::data::apikey::get(crate::data::apikey::Which::Api).is_some());
    o.add_overlay(&badge);
    o.set_valign(gtk::Align::Center);
    o.upcast()
}

/// The top of a tab: "LijnCtrl" wordmark, optional buttons, the profile picture, then the tab's title.
pub fn tab_header(win: &Window, title: &str, trailing: Option<&gtk::Widget>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_margin_start(20);
    row.set_margin_end(20);
    row.set_margin_top(12);
    row.set_size_request(-1, 44);
    let mark = gtk::Label::builder().label("LijnCtrl").css_classes(["ctrl-wordmark"]).xalign(0.0).hexpand(true).build();
    row.append(&mark);
    if let Some(tw) = trailing {
        row.append(tw);
    }
    row.append(&avatar(win));
    b.append(&row);
    b.append(&crate::ui::widgets::tab_title(title));
    b
}

/// The floating tab bar (CtrlBottomBar): a pill only as wide as its tabs, centred, 60 tall, in the
/// see-through bar tone with a thin edge and a soft shadow. The selected tab sits on a soft block of a
/// deeper accent tone (16 corners) with its icon and name; the others show just their icon.
fn tab_bar(stack: &adw::ViewStack, tabs: &[(&'static str, &'static str, &'static str)]) -> gtk::Box {
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    bar.add_css_class("ctrl-tabbar");
    bar.set_halign(gtk::Align::Center);
    bar.set_valign(gtk::Align::End);
    let mut parts: Vec<(&'static str, gtk::Button, gtk::Image, gtk::Label)> = vec![];
    for (name, title, icon_name) in tabs {
        let img = gtk::Image::from_icon_name(icon_name);
        let label = gtk::Label::builder().label(*title).css_classes(["ctrl-tab-label"]).ellipsize(gtk::pango::EllipsizeMode::End).build();
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        inner.set_halign(gtk::Align::Center);
        inner.append(&img);
        inner.append(&label);
        let b = gtk::Button::builder().child(&inner).css_classes(["ctrl-tab"]).tooltip_text(*title).build();
        b.update_property(&[gtk::accessible::Property::Label(title)]);
        let (st, n) = (stack.clone(), *name);
        b.connect_clicked(move |_| {
            if st.visible_child_name().as_deref() != Some(n) {
                crate::ui::widgets::haptic(crate::haptic::TOUCH);
            } else if let Some(page) = st.visible_child() {
                // The tab you are on: back to the top of its list.
                to_top(&page);
            }
            st.set_visible_child_name(n);
        });
        bar.append(&b);
        super::widgets::tab_fits(&bar, &label);
        parts.push((name, b, img, label));
    }
    let update = move |st: &adw::ViewStack| {
        let cur = st.visible_child_name();
        for (name, b, img, label) in &parts {
            let sel = cur.as_deref() == Some(*name);
            if sel {
                b.add_css_class("selected");
            } else {
                b.remove_css_class("selected");
            }
            img.set_pixel_size(if sel { 20 } else { 22 });
            label.set_visible(sel);
            b.set_has_tooltip(!sel);
        }
    };
    update(stack);
    stack.connect_visible_child_name_notify(update);
    bar
}

pub fn page(win: &Window) -> adw::NavigationPage {
    let stack = adw::ViewStack::new();
    // (Each tab as high as it needs to be, not as the highest of them: with the keyboard open there is little height.)
    stack.set_vhomogeneous(false);
    let tabs: [(&str, &str, &str); 4] = [
        ("stops", t("Stops"), "non-starred-symbolic"),
        ("nearby", t("Nearby"), "lijn-near-me-symbolic"),
        ("plan", t("Plan"), "lijn-directions-symbolic"),
        ("search", t("Search"), "system-search-symbolic"),
    ];
    for (name, title, icon) in tabs {
        let content = match name {
            "stops" => crate::ui::stops::tab(win),
            "nearby" => crate::ui::nearby::tab(win),
            "plan" => crate::ui::plan::tab(win),
            _ => crate::ui::search::tab(win),
        };
        let tv = adw::ToolbarView::new();
        tv.set_top_bar_style(adw::ToolbarStyle::Flat);
        tv.set_content(Some(&content));
        stack.add_titled_with_icon(&tv, Some(name), title, icon);
    }
    let bar = tab_bar(&stack, &tabs);
    // The bar floats over the page with the page blurred behind it (blurbar.rs).
    // What the bar blurs gets the page colour, so nothing sharp shows through the blur.
    stack.add_css_class("ctrl-blur-source");
    let bar = crate::ui::blurbar::BlurBar::new(&bar, &stack, 999.0, false);
    bar.set_halign(gtk::Align::Center);
    bar.set_valign(gtk::Align::End);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&stack));
    overlay.add_overlay(&bar);
    crate::ui::room::bar(win.widget(), &bar);
    // LIJNCTRL_TEST_FRAMES=12 (test instances): after 12 s, scrolls the visible tab for 4 s and prints
    // the frame times (with or without blur: CTRL_BLUR=0).
    #[cfg(feature = "testhooks")]
    crate::ui::frametest::schedule(&stack, "LIJNCTRL_TEST_FRAMES");
    win.set_tabs(Some(stack.clone()));
    let tv = adw::ToolbarView::new();
    let h = adw::HeaderBar::builder().show_title(false).build();
    h.set_visible(false);
    tv.add_top_bar(&h);
    tv.set_content(Some(&overlay));
    // Tablets and foldables: the tabs move to a header, the floating bar goes.
    let wide = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MinWidth, 700.0, adw::LengthUnit::Sp));
    wide.add_setter(&bar, "visible", Some(&false.to_value()));
    wide.add_setter(&h, "visible", Some(&true.to_value()));
    let top = adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Wide).build();
    h.set_title_widget(Some(&top));
    h.set_show_title(true);
    win.widget().add_breakpoint(wide);
    adw::NavigationPage::builder().title("LijnCtrl").tag("home").child(&tv).build()
}

/// "Go home" / "Go to work" from the app icon's menu: handled once the tabs are shown (after the
/// lock screen and setup).
pub fn request_launch(target: &str) {
    PENDING.with(|p| p.replace(Some(target.to_string())));
    if let Some(w) = Window::current() {
        run_pending(&w);
    }
}

/// A launch request waiting for the tabs (after the lock screen and setup).
pub fn run_pending(win: &Window) {
    if !win.is_home() || crate::data::lock::enabled_and_locked() {
        return;
    }
    if let Some(target) = PENDING.with(|p| p.borrow_mut().take()) {
        let w = win.clone();
        gtk::glib::idle_add_local_once(move || crate::ui::open_target(&w, &target));
    }
}

/// Runs what was waiting for the tabs: a launch request, and the test hooks.
pub fn after_start(win: &Window) {
    run_pending(win);
    // LIJNCTRL_TEST_SOAK=<secs> (test builds): every few seconds the next tab or screen, for long runs.
    #[cfg(feature = "testhooks")]
    {
        let steps = ["stops", "nearby", "stop/2/200553", "plan", "line/2/4", "search", "settings", "timetable/2/200553", "you", "go/HOME", "town/44021/Gent"]
            .into_iter()
            .map(|t| {
                let w = win.clone();
                (t, std::rc::Rc::new(move || crate::ui::open_target(&w, t)) as std::rc::Rc<dyn Fn()>)
            })
            .collect();
        crate::ui::soak::start(win.widget(), "LIJNCTRL_TEST_SOAK", "LIJNCTRL_TEST_FONT", steps);
    }
    // For checking screens on a device: LIJNCTRL_TAB=plan, LIJNCTRL_PAGE=you|settings|stop/2/200553|…
    if let Ok(t) = crate::hook!("LIJNCTRL_TAB") {
        win.select_tab(&t);
    }
    // Several, a few seconds apart: LIJNCTRL_PAGE=go/HOME,journey/0.
    if let Ok(p) = crate::hook!("LIJNCTRL_PAGE") {
        for (i, target) in p.split(',').map(str::to_string).enumerate() {
            let w = win.clone();
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(300 + 6000 * i as u64), move || crate::ui::open_target(&w, &target));
        }
    }
}

/// Scrolls the tab's main list back to its top (a tap on the tab that is already open): the first
/// scrolled list on screen under `page` that isn't at its top. Animated over a quarter of a second;
/// at once when animations are off or the way is long. At the top already: nothing happens.
fn to_top(page: &gtk::Widget) {
    use adw::prelude::*;
    let mut queue = std::collections::VecDeque::from([page.clone()]);
    while let Some(w) = queue.pop_front() {
        if !w.is_mapped() {
            continue;
        }
        if let Some(sc) = w.downcast_ref::<gtk::ScrolledWindow>() {
            let adj = sc.vadjustment();
            let from = adj.value();
            if from > adj.lower() {
                let animate = gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations()) && from - adj.lower() < 20.0 * adj.page_size().max(1.0);
                if animate {
                    let (a2, to) = (adj.clone(), adj.lower());
                    let target = adw::CallbackAnimationTarget::new(move |v| a2.set_value(v));
                    adw::TimedAnimation::builder().widget(sc).value_from(from).value_to(to).duration(250).easing(adw::Easing::EaseOutCubic).target(&target).build().play();
                } else {
                    adj.set_value(adj.lower());
                }
                return;
            }
        }
        let mut c = w.first_child();
        while let Some(x) = c {
            c = x.next_sibling();
            queue.push_back(x);
        }
    }
}
