// SPDX-License-Identifier: GPL-3.0-only
//! Where you are (Locator.kt), from GeoClue, the phone's own location service, over D-Bus. Read only
//! when you ask (Nearby, "My location" in a route, following you on a map), and never kept. Phosh asks
//! you the first time whether LijnCtrl may use your location.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

const BUS: &str = "org.freedesktop.GeoClue2";
const MANAGER: &str = "/org/freedesktop/GeoClue2/Manager";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fix {
    At(f64, f64),
    /// Location is switched off, or LijnCtrl isn't allowed to use it.
    Off,
    /// No position came in time.
    NoFix,
}

/// For tests on a device: LIJNCTRL_FAKE_LOCATION="51.0543,3.7174".
fn fake() -> Option<(f64, f64)> {
    let v = crate::hook!("LIJNCTRL_FAKE_LOCATION").ok()?;
    let (a, b) = v.split_once(',')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// The phone's location switch (GNOME's privacy setting), when there is one.
pub fn is_off() -> bool {
    if fake().is_some() {
        return false;
    }
    let Some(src) = gio::SettingsSchemaSource::default() else { return false };
    if src.lookup("org.gnome.system.location", true).is_none() {
        return false;
    }
    !gio::Settings::new("org.gnome.system.location").boolean("enabled")
}

async fn call(conn: &gio::DBusConnection, path: &str, iface: &str, method: &str, args: Option<&glib::Variant>) -> Result<glib::Variant, glib::Error> {
    conn.call_future(Some(BUS), path, iface, method, args, None, gio::DBusCallFlags::NONE, 10_000).await
}

async fn set_prop(conn: &gio::DBusConnection, path: &str, name: &str, value: glib::Variant) -> Result<glib::Variant, glib::Error> {
    call(conn, path, "org.freedesktop.DBus.Properties", "Set", Some(&("org.freedesktop.GeoClue2.Client", name, value).to_variant())).await
}

async fn read_location(conn: &gio::DBusConnection, path: &str) -> Option<(f64, f64)> {
    let v = call(conn, path, "org.freedesktop.DBus.Properties", "GetAll", Some(&("org.freedesktop.GeoClue2.Location",).to_variant())).await.ok()?;
    let dict = v.child_value(0);
    let d = glib::VariantDict::new(Some(&dict));
    let lat = d.lookup_value("Latitude", None)?.get::<f64>()?;
    let lon = d.lookup_value("Longitude", None)?.get::<f64>()?;
    Some((lat, lon))
}

/// A running GeoClue client; stops when dropped.
pub struct Watch {
    /// None in a test with a made-up position.
    conn: Option<gio::DBusConnection>,
    client: String,
    sub: Option<gio::SignalSubscriptionId>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        let Some(conn) = self.conn.take() else {
            eprintln!("TEST location: off");
            return;
        };
        if let Some(s) = self.sub.take() {
            #[allow(deprecated)]
            conn.signal_unsubscribe(s);
        }
        let client = self.client.clone();
        glib::MainContext::default().spawn_local(async move {
            let _ = call(&conn, &client, "org.freedesktop.GeoClue2.Client", "Stop", None).await;
        });
    }
}

/// Starts following where you are: `on` gets every new fix (or Off / NoFix once).
pub async fn watch(accuracy_exact: bool, on: impl Fn(Fix) + 'static) -> Option<Watch> {
    if let Some((a, b)) = fake() {
        on(Fix::At(a, b));
        eprintln!("TEST location: on");
        return Some(Watch { conn: None, client: String::new(), sub: None });
    }
    if is_off() {
        on(Fix::Off);
        return None;
    }
    let Ok(conn) = gio::bus_get_future(gio::BusType::System).await else {
        on(Fix::Off);
        return None;
    };
    let client = match call(&conn, MANAGER, "org.freedesktop.GeoClue2.Manager", "GetClient", None).await {
        Ok(v) => match v.get::<(glib::variant::ObjectPath,)>() {
            Some((p,)) => p.as_str().to_string(),
            None => {
                on(Fix::Off);
                return None;
            }
        },
        Err(_) => {
            on(Fix::Off);
            return None;
        }
    };
    let _ = set_prop(&conn, &client, "DesktopId", crate::app_id().to_variant()).await;
    // 8 = exact (GPS) for following on a map; 6 = street level for nearby stops and routes.
    let _ = set_prop(&conn, &client, "RequestedAccuracyLevel", (if accuracy_exact { 8u32 } else { 6u32 }).to_variant()).await;
    let _ = set_prop(&conn, &client, "DistanceThreshold", 5u32.to_variant()).await;
    let on = Rc::new(on);
    let (tx, rx) = async_channel::unbounded::<String>();
    #[allow(deprecated)]
    let sub = conn.signal_subscribe(Some(BUS), Some("org.freedesktop.GeoClue2.Client"), Some("LocationUpdated"), Some(&client), None, gio::DBusSignalFlags::NONE, move |_, _, _, _, _, params| {
        if let Some((_, new)) = params.get::<(glib::variant::ObjectPath, glib::variant::ObjectPath)>() {
            let _ = tx.try_send(new.as_str().to_string());
        }
    });
    let w = Watch { conn: Some(conn.clone()), client: client.clone(), sub: Some(sub) };
    if call(&conn, &client, "org.freedesktop.GeoClue2.Client", "Start", None).await.is_err() {
        on(Fix::Off);
        return None;
    }
    let got = Rc::new(RefCell::new(false));
    {
        let (conn, on, got) = (conn.clone(), on.clone(), got.clone());
        glib::MainContext::default().spawn_local(async move {
            while let Ok(path) = rx.recv().await {
                if let Some((a, b)) = read_location(&conn, &path).await {
                    got.replace(true);
                    on(Fix::At(a, b));
                }
            }
        });
    }
    {
        let (on, got) = (on.clone(), got.clone());
        glib::timeout_add_seconds_local_once(30, move || {
            if !*got.borrow() {
                on(Fix::NoFix);
            }
        });
    }
    Some(w)
}

/// One fix: where you are now (Off / NoFix when it can't be had within 30 seconds).
pub async fn current() -> Fix {
    let (tx, rx) = async_channel::bounded::<Fix>(1);
    let w = watch(false, move |f| {
        let _ = tx.try_send(f);
    })
    .await;
    let r = rx.recv().await.unwrap_or(Fix::NoFix);
    drop(w);
    if matches!(r, Fix::At(..)) {
        crate::data::prefs::update(|p| p.location_allowed = true);
    }
    r
}
