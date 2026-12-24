// SPDX-License-Identifier: GPL-3.0-only
//! "Go home" and "Go to work" on the home screen (Shortcuts.kt). Phosh's app grid shows the desktop
//! entries in ~/.local/share/applications, so "Add to home screen" writes one that starts the route.
//! The entry holds no place: LijnCtrl looks that up itself, after the app lock.

use std::path::PathBuf;

use crate::data::saved::Slot;
use crate::i18n::t;

const HOME: &str = "M10,20v-6h4v6h5v-8h3L12,3 2,12h3v8z";
const WORK: &str = "M20,6h-4V4c0,-1.11 -0.89,-2 -2,-2h-4c-1.11,0 -2,0.89 -2,2v2H4c-1.11,0 -1.99,0.89 -1.99,2L2,19c0,1.11 0.89,2 2,2h16c1.11,0 2,-0.89 2,-2V8c0,-1.11 -0.89,-2 -2,-2zM14,6h-4V4h4v2z";

fn tag(slot: Slot) -> &'static str {
    if slot == Slot::Home { "go-home" } else { "go-to-work" }
}

fn entry(slot: Slot) -> PathBuf {
    gtk::glib::user_data_dir().join("applications").join(format!("{}.shortcut-{}.desktop", crate::app_id(), tag(slot)))
}

fn icon(slot: Slot) -> PathBuf {
    gtk::glib::user_data_dir().join("lijnctrl").join(format!("shortcut-{}.svg", tag(slot)))
}

/// A value in a desktop entry's Exec: in double quotes, with what means something there escaped.
fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\\\\\"),
            '"' | '`' | '$' => {
                out.push_str("\\\\");
                out.push(c);
            }
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn pinned(slot: Slot) -> bool {
    entry(slot).exists()
}

/// Puts the shortcut among the apps. False when it couldn't be written.
pub fn pin(slot: Slot) -> bool {
    let (name, comment, path) = match slot {
        Slot::Home => (t("Go home"), t("Route home from here"), HOME),
        Slot::Work => (t("Go to work"), t("Route to work from here"), WORK),
    };
    let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"128\" height=\"128\" viewBox=\"0 0 128 128\"><rect x=\"8\" y=\"8\" width=\"112\" height=\"112\" rx=\"28\" fill=\"#b48cff\"/><path transform=\"translate(34 34) scale(2.5)\" fill=\"#08080a\" d=\"{path}\"/></svg>\n");
    let text = format!(
        "[Desktop Entry]\nType=Application\nName={name}\nComment={comment}\nExec={} --{}\nIcon={}\nTerminal=false\nCategories=Utility;Maps;\nX-Purism-FormFactor=Workstation;Mobile;\n",
        quote(&crate::alerts::installed_exe()),
        tag(slot),
        icon(slot).display(),
    );
    [(icon(slot), svg), (entry(slot), text)].into_iter().all(|(p, s)| p.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(p, s).is_ok())
}

/// Takes the shortcut away again. False when it's still there.
pub fn unpin(slot: Slot) -> bool {
    let _ = std::fs::remove_file(entry(slot));
    let _ = std::fs::remove_file(icon(slot));
    !pinned(slot)
}

/// "Forgot PIN?": both go.
pub fn forget() {
    unpin(Slot::Home);
    unpin(Slot::Work);
}

#[cfg(test)]
mod tests {
    #[test]
    fn exec_is_quoted() {
        assert_eq!(super::quote("/home/user/.local/bin/lijnctrl"), "\"/home/user/.local/bin/lijnctrl\"");
        assert_eq!(super::quote("/a b/$x%"), "\"/a b/\\\\$x%%\"");
        assert_eq!(super::quote("/a\\b"), "\"/a\\\\\\\\b\"");
    }
}
