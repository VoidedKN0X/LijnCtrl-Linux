// SPDX-License-Identifier: GPL-3.0-only
//! Typing in a question goes on when the window gets lower or is turned. libadwaita 1.10 hides a dialog for one frame when
//! the window crosses 360 px of height or 450 px of width, and a text field in it then loses the focus: the cursor is gone,
//! and with it the on-screen keyboard. Here a dialog that opens on a phone keeps one shape, the sheet, so nothing is hidden;
//! and the field stays in sight when the window gets lower.
use adw::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// libadwaita's own limits for its dialogs.
const NARROW: i32 = 450;
const SHORT: i32 = 360;

/// Call once for a window, before it is shown: for every dialog and question that opens over it.
pub fn dialogs(win: &adw::ApplicationWindow) {
    let calm: Rc<RefCell<Vec<glib::WeakRef<adw::Dialog>>>> = Rc::default();
    let c = calm.clone();
    win.connect_visible_dialog_notify(move |w| {
        let Some(d) = w.visible_dialog() else { return };
        c.borrow_mut().retain(|k| k.upgrade().is_some());
        if c.borrow().iter().any(|k| k.upgrade().as_ref() == Some(&d)) {
            return;
        }
        // A window larger than a phone, upright or on its side, keeps libadwaita's own way.
        let (width, height) = size(w);
        if width > NARROW && height > NARROW {
            return;
        }
        // The dialog's own bin, the one around its sheet; anything else there is another version of libadwaita: left alone.
        let mut child = d.first_child();
        let bin = loop {
            let Some(w) = child else { return };
            child = w.next_sibling();
            let Ok(bin) = w.downcast::<adw::BreakpointBin>() else { continue };
            if bin.child().is_some_and(|s| matches!(s.type_().name(), "AdwFloatingSheet" | "AdwBottomSheet")) {
                break bin;
            }
        };
        // The breakpoint added last goes first, and this one always holds: the bin never changes to another one.
        let always = adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MinWidth, 0., adw::LengthUnit::Px);
        // (libadwaita takes its two classes away with a breakpoint it doesn't know: they are set again right after it.)
        let (dw, ww) = (d.downgrade(), w.downgrade());
        bin.connect_current_breakpoint_notify(move |_| {
            if let (Some(d), Some(w)) = (dw.upgrade(), ww.upgrade()) {
                classes(&d, size(&w));
            }
        });
        bin.add_breakpoint(adw::Breakpoint::new(always));
        c.borrow_mut().push(d.downgrade());
    });
    win.connect_realize(move |w| {
        let (calm, win, before) = (calm.clone(), w.downgrade(), Cell::new((0, 0)));
        if let Some(s) = w.surface() {
            s.connect_layout(move |_, width, height| {
                if before.replace((width, height)) == (width, height) {
                    return;
                }
                for d in calm.borrow().iter().filter_map(|d| d.upgrade()) {
                    classes(&d, (width, height));
                }
                // (in the next frame: only then everything has its new size)
                if let Some(w) = win.upgrade().filter(|w| w.visible_dialog().is_some()) {
                    w.add_tick_callback(|w, _| {
                        in_sight(w);
                        glib::ControlFlow::Break
                    });
                }
            });
        }
    });
}

fn size(w: &adw::ApplicationWindow) -> (i32, i32) {
    w.surface().map_or((w.width(), w.height()), |s| (s.width(), s.height()))
}

/// Scrolls a dialog to the text field you are typing in.
fn in_sight(w: &adw::ApplicationWindow) {
    let Some(f) = gtk::prelude::GtkWindowExt::focus(w).filter(|f| f.is::<gtk::Text>()) else { return };
    if w.visible_dialog().is_some_and(|d| f.is_ancestor(&d)) {
        if let Some(v) = f.ancestor(gtk::Viewport::static_type()).and_downcast::<gtk::Viewport>() {
            v.scroll_to(&f, None);
        }
    }
}

/// The classes libadwaita gives a dialog in a narrow and in a low window: its margins and the small form of a question.
fn classes(d: &adw::Dialog, (width, height): (i32, i32)) {
    for (class, on) in [("narrow", width <= NARROW), ("short", height <= SHORT)] {
        if on != d.has_css_class(class) {
            if on { d.add_css_class(class) } else { d.remove_css_class(class) }
        }
    }
}
