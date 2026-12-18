//! Icon packs. By default Luma uses the icons of whatever pack the system has
//! selected (`~/.local/share/icons`, `/usr/share/icons`, ...) and falls back
//! to its own family for any glyph the pack lacks. The user can also force the
//! built-in family or pick any installed pack.

use gtk::prelude::*;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

/// Pref value for the built-in family.
pub const BUILTIN: &str = "luma";

static BUILTIN_ONLY: AtomicBool = AtomicBool::new(false);

/// Freedesktop names to try, in order, before our own glyph.
const ALIASES: &[(&str, &[&str])] = &[
    ("luma-activity-symbolic", &["utilities-system-monitor-symbolic"]),
    ("luma-back-symbolic", &["go-previous-symbolic"]),
    ("luma-bolt-symbolic", &["system-run-symbolic"]),
    ("luma-check-symbolic", &["object-select-symbolic"]),
    ("luma-close-symbolic", &["window-close-symbolic"]),
    ("luma-edit-symbolic", &["document-edit-symbolic"]),
    ("luma-eject-symbolic", &["media-eject-symbolic"]),
    ("luma-eye-symbolic", &["view-reveal-symbolic", "view-visible-symbolic"]),
    ("luma-forward-symbolic", &["go-next-symbolic"]),
    ("luma-history-symbolic", &["document-open-recent-symbolic"]),
    ("luma-keyboard-symbolic", &["input-keyboard-symbolic"]),
    ("luma-lock-symbolic", &["changes-prevent-symbolic", "system-lock-screen-symbolic"]),
    ("luma-more-symbolic", &["view-more-symbolic", "open-menu-symbolic"]),
    ("luma-options-symbolic", &["emblem-system-symbolic", "preferences-system-symbolic"]),
    ("luma-pause-symbolic", &["media-playback-pause-symbolic"]),
    ("luma-play-symbolic", &["media-playback-start-symbolic"]),
    ("luma-seek-backward-symbolic", &["media-seek-backward-symbolic"]),
    ("luma-seek-forward-symbolic", &["media-seek-forward-symbolic"]),
    ("luma-open-external-symbolic", &["adw-external-link-symbolic"]),
    ("luma-plus-symbolic", &["list-add-symbolic"]),
    ("luma-search-symbolic", &["edit-find-symbolic"]),
    ("luma-sidebar-symbolic", &["sidebar-show-symbolic"]),
    ("luma-sort-asc-symbolic", &["view-sort-ascending-symbolic"]),
    ("luma-sort-desc-symbolic", &["view-sort-descending-symbolic"]),
    ("luma-trash-symbolic", &["user-trash-symbolic"]),
    ("luma-undo-symbolic", &["edit-undo-symbolic"]),
    ("luma-up-symbolic", &["go-up-symbolic"]),
    ("luma-view-columns-symbolic", &["view-column-symbolic"]),
    ("luma-view-grid-symbolic", &["view-grid-symbolic"]),
    ("luma-view-list-symbolic", &["view-list-symbolic"]),
    ("luma-bookmark-symbolic", &["user-bookmarks-symbolic"]),
    ("luma-cloud-symbolic", &["folder-remote-symbolic"]),
    ("luma-desktop-symbolic", &["user-desktop-symbolic"]),
    ("luma-documents-symbolic", &["folder-documents-symbolic"]),
    ("luma-downloads-symbolic", &["folder-download-symbolic"]),
    ("luma-drive-symbolic", &["drive-harddisk-symbolic"]),
    ("luma-folder-symbolic", &["folder-symbolic"]),
    ("luma-home-symbolic", &["user-home-symbolic"]),
    ("luma-music-symbolic", &["folder-music-symbolic"]),
    ("luma-network-symbolic", &["network-workgroup-symbolic"]),
    ("luma-pictures-symbolic", &["folder-pictures-symbolic"]),
    ("luma-removable-symbolic", &["drive-removable-media-symbolic"]),
    ("luma-server-symbolic", &["network-server-symbolic"]),
    ("luma-tag-symbolic", &["tag-symbolic"]),
    ("luma-videos-symbolic", &["folder-videos-symbolic"]),
];

/// First candidate the pack has, else our own glyph.
fn pick(luma: &'static str, has: impl Fn(&str) -> bool, builtin_only: bool) -> &'static str {
    if builtin_only {
        return luma;
    }
    ALIASES.iter().find(|(n, _)| *n == luma).and_then(|(_, alts)| alts.iter().copied().find(|a| has(a))).unwrap_or(luma)
}

/// Icon name to use for one of our glyphs under the active pack. Main thread only.
pub fn themed(luma: &'static str) -> &'static str {
    if BUILTIN_ONLY.load(Ordering::Relaxed) {
        return luma;
    }
    let Some(d) = gtk::gdk::Display::default() else { return luma };
    let theme = gtk::IconTheme::for_display(&d);
    pick(luma, |n| theme.has_icon(n), false)
}

/// File-manager icons that packs draw, in order of preference.
const APP_ICONS: &[&str] = &[
    "system-file-manager",
    "org.gnome.Nautilus",
    "org.gnome.Files",
    "file-manager",
    "org.kde.dolphin",
    "nemo",
    "org.xfce.thunar",
    "Thunar",
    "thunar",
    "pcmanfm",
    "caja",
];

thread_local! {
    static APP_ICON: std::cell::Cell<&'static str> = const { std::cell::Cell::new(crate::application::app::APP_ID) };
}

/// The app's own icon name under the active pack. Main thread only.
pub fn app_icon_name() -> &'static str {
    APP_ICON.with(|c| c.get())
}

/// The active pack's own file-manager icon: its name and file. `None` for the
/// built-in family, or when only the `hicolor` fallback has one (that would be
/// another app's icon, not the pack's).
fn pack_app_icon() -> Option<(&'static str, PathBuf)> {
    if builtin_only() {
        return None;
    }
    let theme = gtk::IconTheme::for_display(&gtk::gdk::Display::default()?);
    APP_ICONS.iter().find_map(|n| {
        if !theme.has_icon(n) {
            return None;
        }
        let icon = theme.lookup_icon(n, &[], 128, 1, gtk::TextDirection::Ltr, gtk::IconLookupFlags::empty());
        let path = icon.file()?.path()?;
        (!path.components().any(|c| c.as_os_str() == "hicolor")).then_some((*n, path))
    })
}

/// Make the app icon follow the active pack: the windows, the About dialog,
/// and (through a user launcher entry) docks, menus and the task bar.
/// Falls back to Luma's own icon when the pack has no file-manager icon.
pub fn sync_app_icon() {
    let found = pack_app_icon();
    let name = found.as_ref().map(|f| f.0).unwrap_or(crate::application::app::APP_ID);
    APP_ICON.with(|c| c.set(name));
    gtk::Window::set_default_icon_name(name);
    for w in gtk::Window::list_toplevels() {
        if let Ok(w) = w.downcast::<gtk::Window>() {
            w.set_icon_name(Some(name));
        }
    }
    let data = gtk::glib::user_data_dir();
    // An earlier version pointed a launcher entry at the file; launchers that
    // look icons up by name showed nothing. Take that entry away.
    let entry = data.join("applications/dev.ridom.Luma.desktop");
    if fs::read_to_string(&entry).is_ok_and(|t| t.lines().any(|l| l.trim() == "X-Luma-Generated=true")) {
        let _ = fs::remove_file(&entry);
    }
    let user_icon = data.join("icons/hicolor/scalable/apps/dev.ridom.Luma.svg");
    if let Err(e) = sync_user_icon(&user_icon, found.as_ref().map(|f| f.1.as_path())) {
        tracing::warn!("could not update the launcher icon: {e}");
    }
}

/// Docks, menus and task bars look the app up by its icon name in their own
/// pack, which may not be Luma's. Packs don't draw `dev.ridom.Luma`, so the
/// name falls through to `hicolor`, where the user folder comes first: a copy
/// of the pack's drawing there is what every launcher shows. With no pack
/// icon (or one that is not SVG) the copy is removed and the installed icon
/// shows again. A file there without our mark is the user's and stays.
fn sync_user_icon(target: &Path, icon: Option<&Path>) -> std::io::Result<()> {
    let existing = fs::read(target).ok();
    if existing.as_ref().is_some_and(|t| !String::from_utf8_lossy(t).contains(SVG_MARK)) {
        return Ok(());
    }
    let svg = icon
        .filter(|p| p.extension().is_some_and(|e| e == "svg"))
        .and_then(|p| fs::read_to_string(p).ok())
        .filter(|t| t.contains("<svg"));
    match svg {
        Some(text) => {
            let text = format!("{}\n{SVG_MARK}\n", text.trim_end());
            if existing.as_deref() == Some(text.as_bytes()) {
                return Ok(());
            }
            if let Some(dir) = target.parent() {
                fs::create_dir_all(dir)?;
            }
            let tmp = target.with_extension("svg.tmp");
            fs::write(&tmp, text)?;
            fs::rename(&tmp, target)?;
        }
        None if existing.is_some() => fs::remove_file(target)?,
        None => return Ok(()),
    }
    // Tell icon caches the folder changed.
    if let Some(theme) = target.ancestors().nth(3) {
        let _ = fs::File::open(theme).and_then(|f| f.set_modified(std::time::SystemTime::now()));
    }
    Ok(())
}

/// Ends the copy Luma writes, so it can tell it from one the user put there.
const SVG_MARK: &str = "<!-- X-Luma-Generated: copied from the icon pack -->";

/// Whether file and folder icons come from our own family.
pub fn builtin_only() -> bool {
    BUILTIN_ONLY.load(Ordering::Relaxed)
}

/// Apply the saved choice: "" = system pack, "luma" = built-in, else a pack name.
pub fn apply(choice: &str) {
    BUILTIN_ONLY.store(choice == BUILTIN, Ordering::Relaxed);
    let Some(s) = gtk::Settings::default() else { return };
    match choice {
        "" | BUILTIN => s.reset_property("gtk-icon-theme-name"),
        name => s.set_gtk_icon_theme_name(Some(name)),
    }
}

/// Names of icon packs found under the XDG icon directories, sorted.
pub fn installed_packs() -> Vec<String> {
    let mut dirs: Vec<PathBuf> = vec![gtk::glib::home_dir().join(".icons"), gtk::glib::user_data_dir().join("icons")];
    dirs.extend(gtk::glib::system_data_dirs().into_iter().map(|d| d.join("icons")));
    let mut out: Vec<String> = dirs.iter().flat_map(|d| packs_in(d)).collect();
    out.sort_by_key(|n| n.to_lowercase());
    out.dedup();
    out
}

/// Packs in one directory: a folder with an `index.theme` that lists icon
/// directories (cursor themes and the `hicolor` fallback are not packs).
fn packs_in(dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(dir) else { return vec![] };
    rd.filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let index = fs::read_to_string(e.path().join("index.theme")).ok()?;
            let usable = index.lines().any(|l| l.starts_with("Directories="))
                && !index.lines().any(|l| l.trim() == "Hidden=true");
            (usable && name != "hicolor" && name != "default").then_some(name)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-tmp/icons").join(name);
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_pack_svg_is_copied_replaced_and_removed() {
        let d = tmp("svg");
        let (a, b, png) = (d.join("a.svg"), d.join("b.svg"), d.join("c.png"));
        fs::write(&a, "<svg>a</svg>").unwrap();
        fs::write(&b, "<svg>b</svg>").unwrap();
        fs::write(&png, "x").unwrap();
        let target = d.join("icons/hicolor/scalable/apps/dev.ridom.Luma.svg");
        sync_user_icon(&target, Some(&a)).unwrap();
        let t = fs::read_to_string(&target).unwrap();
        assert!(t.starts_with("<svg>a</svg>") && t.contains(SVG_MARK), "{t}");
        sync_user_icon(&target, Some(&b)).unwrap();
        assert!(fs::read_to_string(&target).unwrap().starts_with("<svg>b</svg>"));
        sync_user_icon(&target, Some(&png)).unwrap();
        assert!(!target.exists(), "only SVG drawings are copied");
        sync_user_icon(&target, None).unwrap();
        assert!(!target.exists());
    }

    #[test]
    fn an_icon_the_user_put_there_is_left_alone() {
        let d = tmp("own");
        let src = d.join("a.svg");
        fs::write(&src, "<svg>a</svg>").unwrap();
        let target = d.join("dev.ridom.Luma.svg");
        fs::write(&target, "<svg>mine</svg>").unwrap();
        sync_user_icon(&target, Some(&src)).unwrap();
        sync_user_icon(&target, None).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "<svg>mine</svg>");
    }

    #[test]
    fn prefers_the_pack_then_falls_back() {
        assert_eq!(pick("luma-back-symbolic", |n| n == "go-previous-symbolic", false), "go-previous-symbolic");
        assert_eq!(pick("luma-back-symbolic", |_| false, false), "luma-back-symbolic");
        assert_eq!(pick("luma-eye-symbolic", |n| n == "view-visible-symbolic", false), "view-visible-symbolic");
    }

    #[test]
    fn builtin_only_ignores_the_pack() {
        assert_eq!(pick("luma-back-symbolic", |_| true, true), "luma-back-symbolic");
    }

    #[test]
    fn every_alias_names_a_shipped_glyph() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/icons/hicolor/scalable");
        for (n, _) in ALIASES {
            let found = ["actions", "places"].iter().any(|d| root.join(d).join(format!("{n}.svg")).is_file());
            assert!(found, "{n}");
        }
    }
}
