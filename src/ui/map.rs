// SPDX-License-Identifier: GPL-3.0-only
//! An OpenStreetMap map (osmdroid on Android, libshumate here): map tiles from tile.openstreetmap.org,
//! which sees the area you're looking at; tiles are cached on the phone. Light tiles are turned dark
//! in a dark theme. Built without the `maps` feature (quick checks on a PC without libshumate), the
//! map is a plain placeholder.

use std::rc::Rc;

use adw::prelude::*;

use crate::i18n::t;

/// Where the map opens when nothing better is known: the middle of Flanders.
pub const FLANDERS: (f64, f64) = (51.03, 4.40);

#[cfg(feature = "maps")]
mod imp {
    use super::*;
    use gtk::glib;
    use shumate::prelude::*;

    pub struct MapView {
        pub overlay: gtk::Overlay,
        pub map: shumate::Map,
        viewport: shumate::Viewport,
        tiles: shumate::MapLayer,
        paths: Rc<std::cell::RefCell<Vec<shumate::PathLayer>>>,
        pub markers: shumate::MarkerLayer,
        pub top_markers: shumate::MarkerLayer,
    }

    impl MapView {
        pub fn new(interactive: bool) -> Rc<Self> {
            let registry = shumate::MapSourceRegistry::with_defaults();
            let source = registry.by_id(shumate::MAP_SOURCE_OSM_MAPNIK).expect("OpenStreetMap source");
            let map = shumate::Map::new();
            map.set_map_source(&source);
            let viewport = map.viewport().expect("viewport");
            viewport.set_min_zoom_level(7);
            viewport.set_max_zoom_level(19);
            viewport.set_reference_map_source(Some(&source));
            let tiles = shumate::MapLayer::new(&source, &viewport);
            map.add_layer(&tiles);
            let markers = shumate::MarkerLayer::new(&viewport);
            let top_markers = shumate::MarkerLayer::new(&viewport);
            map.add_layer(&markers);
            map.add_layer(&top_markers);
            map.set_hexpand(true);
            map.set_vexpand(true);
            if interactive {
                crate::ui::mapdrag::keep(&map);
            } else {
                map.set_can_target(false);
            }
            let overlay = gtk::Overlay::new();
            overlay.set_child(Some(&map));
            overlay.set_overflow(gtk::Overflow::Hidden);
            let me = Rc::new(Self { overlay, map, viewport, tiles, paths: Default::default(), markers, top_markers });
            me.follow_theme();
            me
        }

        /// This map again for as long as its page is there, without keeping the page. (Weak on the widgets, not on
        /// the Rc: a map without live vehicles has no other owner than the page.)
        pub fn weakly(&self) -> impl Fn() -> Option<Rc<Self>> + use<> {
            let (overlay, map, viewport) = (self.overlay.downgrade(), self.map.downgrade(), self.viewport.downgrade());
            let (tiles, markers, top_markers) = (self.tiles.downgrade(), self.markers.downgrade(), self.top_markers.downgrade());
            let paths = self.paths.clone();
            move || {
                Some(Rc::new(Self {
                    overlay: overlay.upgrade()?,
                    map: map.upgrade()?,
                    viewport: viewport.upgrade()?,
                    tiles: tiles.upgrade()?,
                    paths: paths.clone(),
                    markers: markers.upgrade()?,
                    top_markers: top_markers.upgrade()?,
                }))
            }
        }

        /// Light tiles turned dark in a dark theme, so the map doesn't glare at night.
        fn follow_theme(&self) {
            let sm = adw::StyleManager::default();
            let t = self.tiles.clone();
            let apply = move |dark: bool| {
                if dark {
                    t.add_css_class("dark-tiles");
                } else {
                    t.remove_css_class("dark-tiles");
                }
            };
            apply(sm.is_dark());
            let w = self.tiles.downgrade();
            sm.connect_dark_notify(move |sm| {
                if let Some(t) = w.upgrade() {
                    if sm.is_dark() {
                        t.add_css_class("dark-tiles");
                    } else {
                        t.remove_css_class("dark-tiles");
                    }
                }
            });
        }

        pub fn set_view(&self, lat: f64, lon: f64, zoom: f64) {
            self.viewport.set_zoom_level(zoom);
            self.map.center_on(lat, lon);
        }

        pub fn go_to(&self, lat: f64, lon: f64, zoom: f64) {
            self.map.go_to_full(lat, lon, zoom);
        }

        pub fn center(&self) -> (f64, f64) {
            (self.viewport.latitude(), self.viewport.longitude())
        }

        pub fn zoom(&self) -> f64 {
            self.viewport.zoom_level()
        }

        pub fn size(&self) -> (f64, f64) {
            (self.map.width() as f64, self.map.height() as f64)
        }

        /// Calls `f` whenever the map moves or zooms.
        pub fn connect_moved(&self, f: impl Fn() + 'static) {
            let f = Rc::new(f);
            let f2 = f.clone();
            self.viewport.connect_notify_local(Some("latitude"), move |_, _| f2());
            let f3 = f.clone();
            self.viewport.connect_notify_local(Some("longitude"), move |_, _| f3());
            self.viewport.connect_zoom_level_notify(move |_| f());
        }

        /// A line through `points`, drawn below the markers.
        pub fn add_path(&self, points: &[(f64, f64)], color: &gtk::gdk::RGBA, width: f64, dashed: bool) {
            let layer = shumate::PathLayer::new(&self.viewport);
            layer.set_stroke_color(Some(color));
            layer.set_stroke_width(width);
            for (a, b) in points {
                layer.add_node(&shumate::Coordinate::new_full(*a, *b));
            }
            if dashed {
                unsafe {
                    use glib::translate::ToGlibPtr;
                    let mut list: *mut glib::ffi::GList = std::ptr::null_mut();
                    for v in [2usize, 7] {
                        list = glib::ffi::g_list_append(list, v as glib::ffi::gpointer);
                    }
                    shumate::ffi::shumate_path_layer_set_dash(layer.to_glib_none().0, list);
                    glib::ffi::g_list_free(list);
                }
            }
            self.map.insert_layer_behind(&layer, Some(&self.markers));
            self.paths.borrow_mut().push(layer);
        }

        /// A widget pinned to a place (centred on it).
        pub fn marker(&self, lat: f64, lon: f64, child: &impl IsA<gtk::Widget>, top: bool) -> shumate::Marker {
            let m = shumate::Marker::new();
            m.set_child(Some(child));
            m.set_location(lat, lon);
            if top { self.top_markers.add_marker(&m) } else { self.markers.add_marker(&m) }
            m
        }

        pub fn move_marker(m: &shumate::Marker, lat: f64, lon: f64) {
            m.set_location(lat, lon);
        }

        pub fn remove_marker(&self, m: &shumate::Marker, top: bool) {
            if top { self.top_markers.remove_marker(m) } else { self.markers.remove_marker(m) }
        }

        /// Shows every point, with `pad` pixels around them, once the map knows its size.
        pub fn fit(self: &Rc<Self>, points: Vec<(f64, f64)>, pad: f64, max_zoom: f64) {
            if points.is_empty() {
                return;
            }
            let me = self.clone();
            let attempt = Rc::new(std::cell::Cell::new(0));
            gtk::glib::timeout_add_local(std::time::Duration::from_millis(60), move || {
                let (w, h) = me.size();
                attempt.set(attempt.get() + 1);
                if (w < 10.0 || h < 10.0) && attempt.get() < 60 {
                    return gtk::glib::ControlFlow::Continue;
                }
                let (lat, lon, zoom) = fit_view(&points, w.max(200.0), h.max(200.0), pad, max_zoom);
                me.set_view(lat, lon, zoom);
                gtk::glib::ControlFlow::Break
            });
        }
    }
}

#[cfg(not(feature = "maps"))]
mod imp {
    use super::*;

    /// Stand-in when the map library isn't built in.
    pub struct MapView {
        pub overlay: gtk::Overlay,
    }

    pub struct Marker;

    impl MapView {
        pub fn new(_interactive: bool) -> Rc<Self> {
            let overlay = gtk::Overlay::new();
            let l = gtk::Label::builder().label("OpenStreetMap").css_classes(["dim-label"]).hexpand(true).vexpand(true).build();
            overlay.set_child(Some(&l));
            Rc::new(Self { overlay })
        }
        pub fn weakly(&self) -> impl Fn() -> Option<Rc<Self>> + use<> {
            let overlay = self.overlay.downgrade();
            move || Some(Rc::new(Self { overlay: overlay.upgrade()? }))
        }
        pub fn set_view(&self, _lat: f64, _lon: f64, _zoom: f64) {}
        pub fn go_to(&self, _lat: f64, _lon: f64, _zoom: f64) {}
        pub fn center(&self) -> (f64, f64) {
            FLANDERS
        }
        pub fn zoom(&self) -> f64 {
            16.0
        }
        pub fn size(&self) -> (f64, f64) {
            (360.0, 640.0)
        }
        pub fn connect_moved(&self, _f: impl Fn() + 'static) {}
        pub fn add_path(&self, _points: &[(f64, f64)], _color: &gtk::gdk::RGBA, _width: f64, _dashed: bool) {}
        pub fn marker(&self, _lat: f64, _lon: f64, _child: &impl IsA<gtk::Widget>, _top: bool) -> Marker {
            Marker
        }
        pub fn move_marker(_m: &Marker, _lat: f64, _lon: f64) {}
        pub fn remove_marker(&self, _m: &Marker, _top: bool) {}
        pub fn fit(self: &Rc<Self>, _points: Vec<(f64, f64)>, _pad: f64, _max_zoom: f64) {}
    }
}

pub use imp::MapView;
#[cfg(feature = "maps")]
pub type Marker = shumate::Marker;
#[cfg(not(feature = "maps"))]
pub type Marker = imp::Marker;

#[cfg_attr(not(feature = "maps"), allow(dead_code))]
fn merc_y(lat: f64) -> f64 {
    let s = lat.to_radians().sin().clamp(-0.9999, 0.9999);
    0.5 - ((1.0 + s) / (1.0 - s)).ln() / (4.0 * std::f64::consts::PI)
}

#[cfg_attr(not(feature = "maps"), allow(dead_code))]
fn merc_lat(y: f64) -> f64 {
    let n = std::f64::consts::PI * (1.0 - 2.0 * y);
    n.sinh().atan().to_degrees()
}

/// The centre and zoom that show every point in a w×h view with `pad` pixels around them.
#[cfg_attr(not(feature = "maps"), allow(dead_code))]
pub fn fit_view(points: &[(f64, f64)], w: f64, h: f64, pad: f64, max_zoom: f64) -> (f64, f64, f64) {
    let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for (lat, lon) in points {
        let x = (lon + 180.0) / 360.0;
        let y = merc_y(*lat);
        x0 = x0.min(x);
        x1 = x1.max(x);
        y0 = y0.min(y);
        y1 = y1.max(y);
    }
    let dx = (x1 - x0).max(1e-9);
    let dy = (y1 - y0).max(1e-9);
    let zx = ((w - 2.0 * pad).max(50.0) / (256.0 * dx)).log2();
    let zy = ((h - 2.0 * pad).max(50.0) / (256.0 * dy)).log2();
    let zoom = zx.min(zy).clamp(7.0, max_zoom);
    let cx = (x0 + x1) / 2.0 * 360.0 - 180.0;
    let cy = merc_lat((y0 + y1) / 2.0);
    (cy, cx, zoom)
}

/// Metres across the view's diagonal (for "the stops in this area").
pub fn diagonal_metres(map: &MapView) -> f64 {
    let (lat, _) = map.center();
    let (w, h) = map.size();
    let mpp = 156_543.033_92 * lat.to_radians().cos() / 2f64.powf(map.zoom());
    (w * w + h * h).sqrt() * mpp
}

/// OpenStreetMap's licence asks for this credit on the map.
pub fn credit() -> gtk::Label {
    gtk::Label::builder().label(t("© OpenStreetMap contributors")).css_classes(["map-credit"]).halign(gtk::Align::Start).valign(gtk::Align::End).margin_start(8).margin_bottom(8).build()
}

/// A dot in a style class ("stop-marker", "me-dot", …), as a marker child; tappable when `on` is given.
pub fn dot(class: &str, tooltip: Option<&str>, on: Option<Rc<dyn Fn()>>) -> gtk::Widget {
    match on {
        Some(cb) => {
            let b = gtk::Button::builder().css_classes([class]).build();
            b.set_tooltip_text(tooltip);
            b.connect_clicked(move |_| cb());
            b.upcast()
        }
        None => {
            let b = gtk::Box::builder().css_classes([class]).can_target(false).build();
            b.set_tooltip_text(tooltip);
            b.upcast()
        }
    }
}
