//! `luma --portal`: the backend `xdg-desktop-portal` asks for Open and Save
//! dialogs (`org.freedesktop.impl.portal.FileChooser`), once a portals.conf
//! picks Luma for them (see `services::default_fm`).
//!
//! A small process of its own: the D-Bus activation file starts it when the
//! first dialog is wanted, and it leaves after a minute with nothing open.
//! Each request shows `ui::chooser` and answers the method call when the
//! user picks something or cancels. The portal can withdraw a request
//! through the `org.freedesktop.impl.portal.Request` object at its handle.

use adw::prelude::*;
use gtk::{
    gio,
    glib::{self, Variant, VariantDict, VariantTy},
};
use std::{cell::Cell, ffi::OsStr, os::unix::ffi::OsStrExt, path::PathBuf, rc::Rc, time::Duration};

use crate::application::state::AppState;
use crate::core::default_apps::PORTAL_BUS_NAME;
use crate::ui::chooser::{self, Answer, Filter, Mode, Request};

const PATH: &str = "/org/freedesktop/portal/desktop";
/// How long an idle backend stays around for the next dialog.
const IDLE_EXIT: Duration = Duration::from_secs(60);

const XML: &str = r#"<node>
<interface name="org.freedesktop.impl.portal.FileChooser">
  <method name="OpenFile">
    <arg type="o" name="handle" direction="in"/><arg type="s" name="app_id" direction="in"/>
    <arg type="s" name="parent_window" direction="in"/><arg type="s" name="title" direction="in"/>
    <arg type="a{sv}" name="options" direction="in"/>
    <arg type="u" name="response" direction="out"/><arg type="a{sv}" name="results" direction="out"/>
  </method>
  <method name="SaveFile">
    <arg type="o" name="handle" direction="in"/><arg type="s" name="app_id" direction="in"/>
    <arg type="s" name="parent_window" direction="in"/><arg type="s" name="title" direction="in"/>
    <arg type="a{sv}" name="options" direction="in"/>
    <arg type="u" name="response" direction="out"/><arg type="a{sv}" name="results" direction="out"/>
  </method>
  <method name="SaveFiles">
    <arg type="o" name="handle" direction="in"/><arg type="s" name="app_id" direction="in"/>
    <arg type="s" name="parent_window" direction="in"/><arg type="s" name="title" direction="in"/>
    <arg type="a{sv}" name="options" direction="in"/>
    <arg type="u" name="response" direction="out"/><arg type="a{sv}" name="results" direction="out"/>
  </method>
  <property name="version" type="u" access="read"/>
</interface>
<interface name="org.freedesktop.impl.portal.Request">
  <method name="Close"/>
</interface>
</node>"#;

/// Response codes from the portal specification.
const OK: u32 = 0;
const CANCELLED: u32 = 1;
const FAILED: u32 = 2;

/// A NUL-terminated byte string (`ay`). Read as a fixed array: decoding it
/// as `Vec<u8>` garbled variants that came over the bus.
fn bytes_of(v: &Variant) -> Option<Vec<u8>> {
    let b = v.fixed_array::<u8>().ok()?;
    Some(b.strip_suffix(&[0]).unwrap_or(b).to_vec())
}

fn bytes_path(v: &Variant) -> Option<PathBuf> {
    let b = bytes_of(v)?;
    let b = b.as_slice();
    (!b.is_empty()).then(|| PathBuf::from(OsStr::from_bytes(b)))
}

fn filter_of(v: &Variant) -> Option<Filter> {
    let (name, rules): (String, Vec<(u32, String)>) = v.get()?;
    Some(Filter { name, rules })
}

fn filter_variant(f: &Filter) -> Variant {
    (f.name.clone(), f.rules.clone()).to_variant()
}

/// Turn one portal call into what the chooser needs.
pub fn request(method: &str, title: &str, options: &Variant) -> Option<Request> {
    let d = VariantDict::new(Some(options));
    let flag = |k: &str| d.lookup_value(k, Some(VariantTy::BOOLEAN)).and_then(|v| v.get::<bool>()).unwrap_or(false);
    let string = |k: &str| d.lookup_value(k, Some(VariantTy::STRING)).and_then(|v| v.get::<String>());
    let bytes = |k: &str| d.lookup_value(k, Some(VariantTy::BYTE_STRING)).as_ref().and_then(bytes_path);
    let filters: Vec<Filter> = d
        .lookup_value("filters", VariantTy::new("a(sa(us))").ok())
        .and_then(|v| v.get::<Vec<(String, Vec<(u32, String)>)>>())
        .unwrap_or_default()
        .into_iter()
        .map(|(name, rules)| Filter { name, rules })
        .collect();
    let current_filter = d.lookup_value("current_filter", VariantTy::new("(sa(us))").ok()).as_ref().and_then(filter_of);
    let current_file = bytes("current_file");
    let mut folder = bytes("current_folder");
    let mode = match method {
        "OpenFile" => Mode::Open { multiple: flag("multiple"), directory: flag("directory") },
        "SaveFile" => {
            // Saving over an existing file starts in its folder, with its name.
            let name = string("current_name")
                .or_else(|| current_file.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_default();
            if folder.is_none() {
                folder = current_file.as_ref().and_then(|p| p.parent()).map(PathBuf::from);
            }
            Mode::Save { name }
        }
        "SaveFiles" => {
            let names: Vec<String> = d
                .lookup_value("files", VariantTy::new("aay").ok())
                .map(|v| v.iter().filter_map(|c| bytes_of(&c)).collect::<Vec<_>>())
                .unwrap_or_default()
                .into_iter()
                .filter_map(|b| {
                    let n = String::from_utf8_lossy(&b).into_owned();
                    // Names only: anything with a path in it could escape the folder.
                    chooser::valid_name(&n).is_ok().then_some(n)
                })
                .collect();
            Mode::SaveMany { names }
        }
        _ => return None,
    };
    let title = if title.trim().is_empty() {
        match &mode {
            Mode::Open { directory: true, .. } => "Select Folder",
            Mode::Open { multiple: true, .. } => "Open Files",
            Mode::Open { .. } => "Open File",
            Mode::Save { .. } => "Save File",
            Mode::SaveMany { .. } => "Save Files",
        }
        .to_string()
    } else {
        title.to_string()
    };
    Some(Request { title, accept_label: string("accept_label"), mode, filters, current_filter, folder })
}

/// `(response, results)` as the portal expects them.
fn reply(a: &Answer) -> Variant {
    let d = VariantDict::new(None);
    let code = match a {
        Answer::Picked { uris, filter } => {
            d.insert_value("uris", &uris.to_variant());
            if let Some(f) = filter {
                d.insert_value("current_filter", &filter_variant(f));
            }
            // No choices are offered, so none are returned.
            d.insert_value("choices", &Vec::<(String, String)>::new().to_variant());
            OK
        }
        Answer::Cancelled => CANCELLED,
    };
    Variant::tuple_from_iter([code.to_variant(), d.end()])
}

struct Backend {
    app: adw::Application,
    state: Rc<AppState>,
    open: Cell<u32>,
    idle_gen: Cell<u64>,
}

impl Backend {
    /// Quit once nothing has been open for a while.
    fn schedule_exit(self: &Rc<Self>) {
        let g = self.idle_gen.get() + 1;
        self.idle_gen.set(g);
        let me = Rc::downgrade(self);
        glib::timeout_add_local_once(IDLE_EXIT, move || {
            if let Some(b) = me.upgrade()
                && b.idle_gen.get() == g
                && b.open.get() == 0
            {
                b.app.quit();
            }
        });
    }

    fn handle(
        self: &Rc<Self>,
        conn: &gio::DBusConnection,
        method: &str,
        params: &Variant,
        inv: gio::DBusMethodInvocation,
    ) {
        let fail = |inv: gio::DBusMethodInvocation| {
            inv.return_value(Some(&Variant::tuple_from_iter([FAILED.to_variant(), VariantDict::new(None).end()])))
        };
        let (Some(handle), Some(title), Some(options)) = (
            params.try_child_value(0).and_then(|v| v.str().map(str::to_string)),
            params.try_child_value(3).and_then(|v| v.get::<String>()),
            params.try_child_value(4),
        ) else {
            return fail(inv);
        };
        let Some(req) = request(method, &title, &options) else { return fail(inv) };

        self.open.set(self.open.get() + 1);
        let me = self.clone();
        let reg: Rc<Cell<Option<gio::RegistrationId>>> = Rc::default();
        let (conn2, reg2) = (conn.clone(), reg.clone());
        let window = chooser::open(self.app.upcast_ref(), self.state.clone(), req, move |answer| {
            inv.return_value(Some(&reply(&answer)));
            if let Some(id) = reg2.take() {
                let _ = conn2.unregister_object(id);
            }
            me.open.set(me.open.get().saturating_sub(1));
            if me.open.get() == 0 {
                me.schedule_exit();
            }
        });

        // The app may withdraw its request: Request.Close at the handle.
        let Ok(info) = gio::DBusNodeInfo::for_xml(XML) else { return };
        let Some(iface) = info.lookup_interface("org.freedesktop.impl.portal.Request") else { return };
        let w = window.downgrade();
        match conn
            .register_object(&handle, &iface)
            .method_call(move |_, _, _, _, _, _, inv| {
                if let Some(w) = w.upgrade() {
                    w.close();
                }
                inv.return_value(None);
            })
            .build()
        {
            Ok(id) => reg.set(Some(id)),
            Err(e) => tracing::debug!("request object {handle}: {e}"),
        }
    }
}

/// `GDK_DEBUG` with portals switched off and every other flag kept.
fn without_portals(gdk_debug: &str) -> String {
    gdk_debug
        .split([',', ':', ' '])
        .filter(|f| !f.is_empty() && *f != "portals" && *f != "no-portals")
        .chain(["no-portals"])
        .collect::<Vec<_>>()
        .join(",")
}

/// This process *is* a portal backend. `xdg-desktop-portal` starts it while
/// it is itself starting, and waits for it before it answers anyone. If GTK
/// or libadwaita here asked a portal for settings during startup, both
/// sides would wait on each other until D-Bus gives up (25 s), and the
/// portal would come up with no file chooser at all for the session.
/// Luma's own setting `GDK_DEBUG=portals` makes that certain.
fn keep_off_portals() {
    let gdk_debug = without_portals(&std::env::var("GDK_DEBUG").unwrap_or_default());
    // SAFETY: called first thing in `run`, before GTK or GIO start any thread.
    unsafe {
        std::env::remove_var("GTK_USE_PORTAL");
        std::env::set_var("GDK_DEBUG", gdk_debug);
        std::env::set_var("ADW_DISABLE_PORTAL", "1");
    }
}

pub fn run() -> glib::ExitCode {
    keep_off_portals();
    // Same id as Luma, so the window carries Luma's name and icon and
    // window rules written for Luma apply. Not unique: the main app keeps
    // the name on the bus.
    let app = adw::Application::builder()
        .application_id(crate::application::app::APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_startup(|app| {
        crate::application::app::setup_display();
        let state = AppState::open();
        crate::application::icons::apply(&state.prefs.icon_pack.borrow());
        crate::ui::window::apply_color_scheme(&state.prefs.color_scheme.borrow());
        // Held until the idle timer lets go.
        std::mem::forget(app.hold());
        let backend = Rc::new(Backend { app: app.clone(), state, open: Cell::new(0), idle_gen: Cell::new(0) });
        backend.schedule_exit();
        let Ok(info) = gio::DBusNodeInfo::for_xml(XML) else { return };
        let Some(iface) = info.lookup_interface("org.freedesktop.impl.portal.FileChooser") else { return };
        let app2 = app.clone();
        gio::bus_own_name(
            gio::BusType::Session,
            PORTAL_BUS_NAME,
            gio::BusNameOwnerFlags::NONE,
            move |conn, _| {
                let b = backend.clone();
                let c2 = conn.clone();
                let res = conn
                    .register_object(PATH, &iface)
                    .method_call(move |_c, _sender, _path, _iface, method, params, inv| {
                        b.handle(&c2, method, &params, inv);
                    })
                    .property(|_, _, _, _, _| 4u32.to_variant())
                    .build();
                if let Err(e) = res {
                    tracing::warn!("could not export the file chooser: {e}");
                }
            },
            |_, _| {},
            // Another backend already runs: nothing to do here.
            move |_, _| app2.quit(),
        );
    });
    app.connect_activate(|_| {});
    // GTK must not read Luma's own arguments as files.
    app.run_with_args(&["luma"])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(pairs: &[(&str, Variant)]) -> Variant {
        let d = VariantDict::new(None);
        for (k, v) in pairs {
            d.insert_value(k, v);
        }
        d.end()
    }

    #[test]
    fn portals_are_switched_off() {
        assert_eq!(without_portals(""), "no-portals");
        assert_eq!(without_portals("portals"), "no-portals");
        assert_eq!(without_portals("events,portals:misc"), "events,misc,no-portals");
        assert_eq!(without_portals("no-portals"), "no-portals");
    }

    #[test]
    fn open_options_are_read() {
        let filters = vec![("Images".to_string(), vec![(0u32, "*.png".to_string()), (1, "image/jpeg".to_string())])];
        let o = opts(&[
            ("multiple", true.to_variant()),
            ("filters", filters.to_variant()),
            ("current_folder", Variant::array_from_fixed_array(b"/tmp\0")),
            ("accept_label", "_Upload".to_variant()),
        ]);
        let r = request("OpenFile", "", &o).unwrap();
        assert_eq!(r.mode, Mode::Open { multiple: true, directory: false });
        assert_eq!(r.title, "Open Files");
        assert_eq!(r.folder, Some(PathBuf::from("/tmp")));
        assert_eq!(r.filters[0].rules[1], (1, "image/jpeg".into()));
        assert_eq!(r.accept_label.as_deref(), Some("_Upload"));
    }

    #[test]
    fn folders_from_text_variants() {
        // As gdbus and xdg-desktop-portal send them.
        let o = Variant::parse(None, "{'current_folder': <b'/tmp'>}").unwrap();
        let r = request("OpenFile", "", &o).unwrap();
        assert_eq!(r.folder, Some(PathBuf::from("/tmp")));
    }

    #[test]
    fn save_starts_beside_the_current_file() {
        let o = opts(&[("current_file", Variant::array_from_fixed_array(b"/home/u/notes.txt\0"))]);
        let r = request("SaveFile", "Export", &o).unwrap();
        assert_eq!(r.mode, Mode::Save { name: "notes.txt".into() });
        assert_eq!(r.folder, Some(PathBuf::from("/home/u")));
        assert_eq!(r.title, "Export");
    }

    #[test]
    fn save_files_drops_names_with_paths() {
        let names: Vec<Vec<u8>> = vec![b"a.txt\0".to_vec(), b"../evil\0".to_vec(), b"b/c\0".to_vec()];
        let o = opts(&[("files", names.to_variant())]);
        let r = request("SaveFiles", "", &o).unwrap();
        assert_eq!(r.mode, Mode::SaveMany { names: vec!["a.txt".into()] });
        assert!(request("Bogus", "", &o).is_none());
    }

    #[test]
    fn answers_carry_the_uris() {
        let a = Answer::Picked { uris: vec!["file:///tmp/a".into()], filter: None };
        let v = reply(&a);
        assert_eq!(v.child_value(0).get::<u32>(), Some(OK));
        let d = VariantDict::new(Some(&v.child_value(1)));
        assert_eq!(
            d.lookup_value("uris", None).and_then(|v| v.get::<Vec<String>>()),
            Some(vec!["file:///tmp/a".into()])
        );
        assert_eq!(reply(&Answer::Cancelled).child_value(0).get::<u32>(), Some(CANCELLED));
    }
}
