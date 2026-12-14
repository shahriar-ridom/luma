//! Application menubar, exported on the session bus for global-menu hosts.
//!
//! GTK4 publishes the model given to `Application::set_menubar` as
//! `org.gtk.Menus` at `/dev/ridom/Luma/menus/menubar`, and the window's
//! actions as `org.gtk.Actions`. Menu hosts (e.g. KDE's gmenudbusmenuproxy)
//! pick it up from there. Nothing is drawn inside the window.
//!
//! Every entry targets an existing `win.*` action, so enabled/disabled state
//! follows the focused window and the selection automatically.

use gtk::{gio, prelude::*};

use crate::application::state::AppState;

/// Quit (all windows).
pub const QUIT_ACCEL: &str = "<Control>q";

fn item(label: &str, id: &str, state: &AppState) -> gio::MenuItem {
    let it = gio::MenuItem::new(Some(label), Some(&format!("win.{id}")));
    let accel = state.prefs.accel(id);
    if !accel.is_empty() {
        // Display hint for the host; Luma's own shortcut controllers do the
        // actual key handling, so no GTK accelerator is registered.
        it.set_attribute_value("accel", Some(&accel.to_variant()));
    }
    it
}

fn section(state: &AppState, entries: &[(&str, &str)]) -> gio::Menu {
    let m = gio::Menu::new();
    for (label, id) in entries {
        m.append_item(&item(label, id, state));
    }
    m
}

pub fn build(state: &AppState) -> gio::Menu {
    let bar = gio::Menu::new();
    let submenu = |sections: &[&[(&str, &str)]]| {
        let m = gio::Menu::new();
        for entries in sections {
            m.append_section(None, &section(state, entries));
        }
        m
    };

    let file = submenu(&[
        &[("New Window", "new-window"), ("New Tab", "new-tab"), ("New Folder", "new-folder"), ("New File", "new-file")],
        &[("Open", "open"), ("Open With…", "open-with"), ("Open Terminal Here", "open-terminal")],
        &[("Rename…", "rename"), ("Tags…", "tags"), ("Properties", "properties")],
        &[
            ("Compress…", "compress"),
            ("Extract Here", "extract-here"),
            ("Extract To…", "extract-to"),
            ("Browse Archive…", "browse-archive"),
            ("Convert…", "convert"),
        ],
        &[("Move to Trash", "trash"), ("Delete Permanently…", "delete")],
    ]);
    let leave = section(state, &[("Close Tab", "close-tab"), ("Close Window", "close")]);
    let quit = gio::MenuItem::new(Some("Quit"), Some("app.quit"));
    quit.set_attribute_value("accel", Some(&QUIT_ACCEL.to_variant()));
    leave.append_item(&quit);
    file.append_section(None, &leave);
    bar.append_submenu(Some("_File"), &file);

    let edit = submenu(&[
        &[("Undo", "undo")],
        &[("Cut", "cut"), ("Copy", "copy"), ("Paste", "paste"), ("Copy Path", "copy-path")],
        &[("Select All", "select-all")],
        &[("Filter…", "find"), ("Search Files…", "search")],
        &[("Settings…", "settings")],
    ]);
    bar.append_submenu(Some("_Edit"), &edit);

    let view = submenu(&[&[
        ("Icons", "view-grid"),
        ("List", "view-list"),
        ("Columns", "view-column"),
        ("Gallery", "view-gallery"),
    ]]);
    let toggles = section(
        state,
        &[
            ("Show Hidden Files", "toggle-hidden"),
            ("Sidebar", "toggle-sidebar"),
            ("Split View", "split-view"),
            ("Quick Look", "quick-preview"),
        ],
    );
    toggles.append(Some("Git Status"), Some("win.git-enabled"));
    view.append_section(None, &toggles);
    let appearance = gio::Menu::new();
    for (label, val) in [("System", "default"), ("Light", "light"), ("Dark", "dark")] {
        let it = gio::MenuItem::new(Some(label), None);
        it.set_action_and_target_value(Some("win.color-scheme"), Some(&val.to_variant()));
        appearance.append_item(&it);
    }
    let theme = gio::Menu::new();
    theme.append_submenu(Some("Appearance"), &appearance);
    theme.append_submenu(Some("Icon Pack"), &crate::ui::window::icon_pack_menu());
    view.append_section(None, &theme);
    view.append_section(None, &section(state, &[("Refresh", "refresh")]));
    bar.append_submenu(Some("_View"), &view);

    let go = submenu(&[
        &[("Back", "back"), ("Forward", "forward"), ("Enclosing Folder", "parent")],
        &[("Location…", "focus-location"), ("Connect to Server…", "connect-server")],
        &[("Add to Favorites", "bookmark-add"), ("Remove from Favorites", "favorite-remove")],
        &[("Reopen Closed Tab", "reopen-tab")],
    ]);
    bar.append_submenu(Some("_Go"), &go);

    let tools = submenu(&[
        &[("Compare Files…", "compare"), ("Find Duplicate Files…", "find-duplicates")],
        &[("Storage & Disk Usage…", "storage"), ("Disk Manager…", "disk-manager")],
        &[("Custom Actions & Plugins…", "extensions")],
    ]);
    bar.append_submenu(Some("_Tools"), &tools);

    let window =
        submenu(&[&[("Next Tab", "next-tab"), ("Previous Tab", "prev-tab"), ("Duplicate Tab", "duplicate-tab")]]);
    bar.append_submenu(Some("_Window"), &window);

    let help = section(
        state,
        &[("Keyboard Shortcuts", "shortcuts"), ("Check for Updates…", "check-updates"), ("About Luma", "about")],
    );
    bar.append_submenu(Some("_Help"), &help);

    bar
}

/// (Re)publish the menubar; call again whenever shortcuts change.
pub fn install(app: &gtk::Application, state: &AppState) {
    app.set_menubar(Some(&build(state)));
}
