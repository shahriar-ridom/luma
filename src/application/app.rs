use adw::prelude::*;
use gtk::{gio, glib};
use std::{cell::OnceCell, rc::Rc};

use crate::application::state::AppState;
use crate::ui::window::FmWindow;

/// Filled by `startup`; every later handler (activate, open, D-Bus) reads it.
type SharedState = Rc<OnceCell<Rc<AppState>>>;

fn ready(state: &SharedState) -> Rc<AppState> {
    state.get().expect("startup runs before any other handler").clone()
}

pub const APP_ID: &str = "dev.ridom.Luma";

/// Stylesheet and Luma's own icons, for the main app and the portal alike.
pub fn setup_display() {
    let Some(d) = gtk::gdk::Display::default() else { return };
    crate::application::theme::install(&d);
    // Our icon family ships inside the binary (and in packages).
    match crate::application::resources::icon_search_path(&glib::user_cache_dir()) {
        Ok(dir) => {
            // First, so this build's own app icon beats an older installed copy.
            let theme = gtk::IconTheme::for_display(&d);
            let mut paths = vec![dir];
            paths.extend(theme.search_path());
            let refs: Vec<&std::path::Path> = paths.iter().map(|p| p.as_path()).collect();
            theme.set_search_path(&refs);
        }
        Err(e) => tracing::warn!("could not unpack icons: {e}"),
    }
    gtk::Window::set_default_icon_name(APP_ID);
}

pub fn run() -> glib::ExitCode {
    #[allow(unused_mut)]
    let mut flags = gio::ApplicationFlags::HANDLES_OPEN;
    // Debug demos run beside a normal instance instead of handing off to it.
    #[cfg(debug_assertions)]
    if ["FM_ISLAND_DEMO", "FM_QUICKLOOK", "LUMA_UPDATE_FROM"].iter().any(|v| std::env::var(v).is_ok()) {
        flags |= gio::ApplicationFlags::NON_UNIQUE;
    }
    let app = adw::Application::builder().application_id(APP_ID).flags(flags).build();
    // The database and the plugins are opened in `startup`, which GIO runs only
    // in the primary instance. A second `luma file.txt` that merely hands its
    // files over (and exits) never touches either.
    let state: SharedState = Rc::default();
    let opening = state.clone();
    app.connect_startup(move |app| {
        opening.set(AppState::open()).ok();
        // Only the primary instance answers other apps' "show in folder" requests.
        own_file_manager_bus_name(app, opening.clone());
        setup_display();
        crate::application::icons::apply(&ready(&opening).prefs.icon_pack.borrow());
        crate::application::icons::sync_app_icon();
        // Reads and writes small files: off the main thread.
        drop(gio::spawn_blocking(crate::services::default_fm::refresh_services));
        // So the first Share menu already knows the phones in reach.
        crate::integrations::share::refresh_devices();
    });
    // Quit closes every window through its own close request, so a window with
    // operations still running asks before it goes.
    let quit = gio::SimpleAction::new("quit", None);
    quit.connect_activate(glib::clone!(
        #[weak]
        app,
        move |_, _| {
            for w in app.windows() {
                w.close();
            }
        }
    ));
    app.add_action(&quit);
    app.set_accels_for_action("app.quit", &[crate::ui::menubar::QUIT_ACCEL]);
    let menu_state = state.clone();
    app.connect_startup(move |app| crate::ui::globalmenu::start(app.upcast_ref(), ready(&menu_state)));
    let update_state = state.clone();
    app.connect_startup(move |app| crate::ui::update::start(app, ready(&update_state)));
    let activate_state = state.clone();
    app.connect_activate(move |app| {
        let activate_state = ready(&activate_state);
        // First window restores the previous session; later ones start at home.
        let first = app.windows().is_empty();
        let (paths, active) =
            if first { activate_state.db.load_session().unwrap_or_default() } else { (vec![glib::home_dir()], 0) };
        FmWindow::new(app, activate_state.clone(), first, paths, active).present();
    });
    // `luma /some/folder file.txt` and desktop-entry %U launches.
    let st = state.clone();
    app.connect_open(move |app, files, _| {
        let st = ready(&st);
        let paths: Vec<std::path::PathBuf> = files.iter().filter_map(|f| f.path()).collect();
        let existing = app.windows().into_iter().find_map(|w| w.downcast::<FmWindow>().ok());
        match existing {
            Some(w) => w.open_locations(paths, false),
            None => {
                let (session, active) = st.db.load_session().unwrap_or_default();
                let w = FmWindow::new(app, st.clone(), true, session, active);
                w.open_locations(paths, false);
            }
        }
    });
    app.run()
}

const FILE_MANAGER1: &str = r#"<node><interface name="org.freedesktop.FileManager1">
  <method name="ShowFolders"><arg type="as" name="URIs" direction="in"/><arg type="s" name="StartupId" direction="in"/></method>
  <method name="ShowItems"><arg type="as" name="URIs" direction="in"/><arg type="s" name="StartupId" direction="in"/></method>
  <method name="ShowItemProperties"><arg type="as" name="URIs" direction="in"/><arg type="s" name="StartupId" direction="in"/></method>
</interface></node>"#;

thread_local! {
    static FM1: std::cell::RefCell<Option<(adw::Application, SharedState, gio::OwnerId)>> = Default::default();
}

/// Ask for the "Show in folder" name again, taking it from another file
/// manager that allows it (after Luma became the default), or giving it up to
/// one that asks (after it stopped being the default).
pub fn reclaim_file_manager_name(replace: bool) {
    let Some((app, state, id)) = FM1.with(|f| f.borrow_mut().take()) else { return };
    gio::bus_unown_name(id);
    own_file_manager_bus_name_with(&app, state, replace);
}

/// Answer other apps' "show in folder" requests (org.freedesktop.FileManager1).
/// Another file manager that already owns the name keeps it, unless Luma is
/// the default; Luma lets the default file manager take it over.
fn own_file_manager_bus_name(app: &adw::Application, state: SharedState) {
    // Whether Luma is the default reads the user's mimeapps lists: off the main thread.
    let app = app.clone();
    glib::spawn_future_local(async move {
        let ours = gio::spawn_blocking(|| {
            crate::services::default_fm::current_default().as_deref() == Some(crate::core::default_apps::DESKTOP_ID)
        })
        .await
        .unwrap_or(false);
        own_file_manager_bus_name_with(&app, state, ours);
    });
}

fn own_file_manager_bus_name_with(app: &adw::Application, state: SharedState, replace: bool) {
    let Ok(info) = gio::DBusNodeInfo::for_xml(FILE_MANAGER1) else { return };
    let Some(iface) = info.lookup_interface("org.freedesktop.FileManager1") else { return };
    let (app0, state0) = (app.clone(), state.clone());
    let app = app.clone();
    let mut flags = gio::BusNameOwnerFlags::ALLOW_REPLACEMENT;
    if replace {
        flags |= gio::BusNameOwnerFlags::REPLACE;
    }
    // Registered while the name is ours, so a later claim can register again.
    let reg: Rc<std::cell::Cell<Option<gio::RegistrationId>>> = Rc::default();
    let reg_lost = reg.clone();
    let id = gio::bus_own_name(
        gio::BusType::Session,
        "org.freedesktop.FileManager1",
        flags,
        move |conn, _| {
            if let Some(old) = reg.take() {
                let _ = conn.unregister_object(old);
            }
            let (app, state) = (app.clone(), state.clone());
            let res = conn
                .register_object("/org/freedesktop/FileManager1", &iface)
                .method_call(move |_c, _sender, _path, _iface, method, params, invocation| {
                    let uris: Vec<String> = params.child_value(0).get().unwrap_or_default();
                    let paths: Vec<std::path::PathBuf> =
                        uris.iter().filter_map(|u| gio::File::for_uri(u).path()).collect();
                    let state = ready(&state);
                    let window =
                        app.windows().into_iter().find_map(|w| w.downcast::<FmWindow>().ok()).unwrap_or_else(|| {
                            let (session, active) = state.db.load_session().unwrap_or_default();
                            FmWindow::new(&app, state.clone(), true, session, active)
                        });
                    match method {
                        "ShowFolders" => window.open_locations(paths, false),
                        // Files are selected inside their folder; folders themselves are opened.
                        _ => window.open_locations(paths, method == "ShowItemProperties"),
                    }
                    invocation.return_value(None);
                })
                .build();
            match res {
                Ok(r) => reg.set(Some(r)),
                Err(e) => tracing::debug!("FileManager1 registration failed: {e}"),
            }
        },
        |_, _| {},
        move |conn, name| {
            if let (Some(r), Some(conn)) = (reg_lost.take(), conn) {
                let _ = conn.unregister_object(r);
            }
            tracing::debug!("{name} not held (another file manager owns it)");
        },
    );
    FM1.with(|f| *f.borrow_mut() = Some((app0, state0, id)));
}
