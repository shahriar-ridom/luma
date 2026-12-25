//! Text and path rules for making Luma the default file manager, with no I/O.
//!
//! Three freedesktop mechanisms decide which app other programs reach for:
//!
//! - `mimeapps.list`: the default handler of `inode/directory` opens folders
//!   (file managers, "Open folder" in a browser's downloads, `xdg-open`).
//! - `org.freedesktop.FileManager1` on the session bus: "Show in folder".
//!   A D-Bus activation file starts Luma when nobody owns the name.
//! - `org.freedesktop.impl.portal.FileChooser`: the backend
//!   `xdg-desktop-portal` asks for Open and Save dialogs. Which backend
//!   answers is set per desktop in `portals.conf`.
//!
//! `services::default_fm` reads and writes the files; everything that decides
//! what goes into them lives here so it can be tested.

use std::path::{Path, PathBuf};

pub const DESKTOP_ID: &str = "dev.ridom.Luma.desktop";
pub const FOLDER_MIME: &str = "inode/directory";
pub const FILE_MANAGER1: &str = "org.freedesktop.FileManager1";
/// Our portal backend's bus name and `.portal` file stem.
pub const PORTAL_BACKEND: &str = "luma";
pub const PORTAL_BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.luma";
pub const CHOOSER_IFACE: &str = "org.freedesktop.impl.portal.FileChooser";
/// Every file Luma writes for this carries this line, so it is only ever
/// removed or replaced by Luma when it is Luma's own.
pub const MARKER: &str = "# Written by Luma";

const DEFAULTS: &str = "Default Applications";
const ADDED: &str = "Added Associations";

/// One `[section]` of an ini-like file: its header line and body lines.
struct Section {
    name: Option<String>,
    lines: Vec<String>,
}

fn sections(text: &str) -> Vec<Section> {
    let mut out = vec![Section { name: None, lines: Vec::new() }];
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            out.push(Section { name: Some(t[1..t.len() - 1].to_string()), lines: Vec::new() });
        } else {
            out.last_mut().expect("never empty").lines.push(line.to_string());
        }
    }
    out
}

fn render(secs: &[Section]) -> String {
    let mut s = String::new();
    for sec in secs {
        if let Some(n) = &sec.name {
            s.push_str(&format!("[{n}]\n"));
        }
        for l in &sec.lines {
            s.push_str(l);
            s.push('\n');
        }
    }
    s
}

fn key_of(line: &str) -> Option<&str> {
    let t = line.trim_start();
    if t.starts_with('#') || t.starts_with(';') {
        return None;
    }
    t.split_once('=').map(|(k, _)| k.trim())
}

fn value_of<'a>(secs: &'a [Section], section: &str, key: &str) -> Option<&'a str> {
    secs.iter()
        .filter(|s| s.name.as_deref() == Some(section))
        .flat_map(|s| s.lines.iter())
        .find(|l| key_of(l) == Some(key))
        .and_then(|l| l.split_once('=').map(|(_, v)| v.trim()))
}

/// Set `key=value` in `[section]`, adding the section or the key if missing.
/// `None` removes the key.
fn set_key(secs: &mut Vec<Section>, section: &str, key: &str, value: Option<&str>) {
    let idx = match secs.iter().position(|s| s.name.as_deref() == Some(section)) {
        Some(i) => i,
        None if value.is_none() => return,
        None => {
            // Keep a blank line between sections for people reading the file.
            if let Some(last) = secs.last_mut()
                && last.lines.last().is_some_and(|l| !l.trim().is_empty())
            {
                last.lines.push(String::new());
            }
            secs.push(Section { name: Some(section.into()), lines: Vec::new() });
            secs.len() - 1
        }
    };
    let lines = &mut secs[idx].lines;
    let at = lines.iter().position(|l| key_of(l) == Some(key));
    match (at, value) {
        (Some(i), Some(v)) => lines[i] = format!("{key}={v}"),
        (Some(i), None) => {
            lines.remove(i);
        }
        (None, Some(v)) => {
            // Before trailing blank lines, so the gap to the next section stays.
            let end = lines.iter().rposition(|l| !l.trim().is_empty()).map_or(0, |i| i + 1);
            lines.insert(end, format!("{key}={v}"));
        }
        (None, None) => {}
    }
}

/// The first desktop file listed as the default for `mime`.
pub fn default_for(mimeapps: &str, mime: &str) -> Option<String> {
    let secs = sections(mimeapps);
    let v = value_of(&secs, DEFAULTS, mime)?;
    v.split(';').map(str::trim).find(|s| !s.is_empty()).map(str::to_string)
}

/// `mimeapps.list` with `desktop` as the default for `mime` (or, with `None`,
/// without a default for it, so the system's choice applies again). The
/// rest of the file is kept as it was.
pub fn with_default(mimeapps: &str, mime: &str, desktop: Option<&str>) -> String {
    let mut secs = sections(mimeapps);
    set_key(&mut secs, DEFAULTS, mime, desktop.map(|d| format!("{d};")).as_deref());
    if let Some(d) = desktop {
        // Also first among the associations, which some desktops read instead.
        let rest: Vec<String> = value_of(&secs, ADDED, mime)
            .unwrap_or("")
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != d)
            .map(str::to_string)
            .collect();
        let list = std::iter::once(d.to_string()).chain(rest).map(|s| s + ";").collect::<String>();
        set_key(&mut secs, ADDED, mime, Some(&list));
    }
    render(&secs)
}

/// The `mimeapps.list` files to update, most specific first: one per desktop
/// in `XDG_CURRENT_DESKTOP` (`kde-mimeapps.list`), which win over the plain
/// one, then `mimeapps.list` itself.
pub fn mimeapps_paths(config_home: &Path, desktops: &[String]) -> Vec<PathBuf> {
    desktops
        .iter()
        .map(|d| config_home.join(format!("{d}-mimeapps.list")))
        .chain(std::iter::once(config_home.join("mimeapps.list")))
        .collect()
}

/// `XDG_CURRENT_DESKTOP` as the portal and mimeapps files name desktops:
/// lower case, in order (`KDE:Plasma` gives `kde`, `plasma`).
pub fn desktops(xdg_current_desktop: &str) -> Vec<String> {
    xdg_current_desktop
        .split(':')
        .map(|d| d.trim().to_ascii_lowercase())
        .filter(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .collect()
}

// ---- portals.conf ----------------------------------------------------------

/// Where `xdg-desktop-portal` looks for its configuration, in the order it
/// looks (the first that exists is the only one it reads; see portals.conf(5)).
pub fn portal_conf_candidates(
    config_home: &Path,
    config_dirs: &[PathBuf],
    data_home: &Path,
    data_dirs: &[PathBuf],
    desktops: &[String],
) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = vec![config_home.join("xdg-desktop-portal")];
    roots.extend(config_dirs.iter().map(|d| d.join("xdg-desktop-portal")));
    roots.push(PathBuf::from("/etc/xdg-desktop-portal"));
    roots.push(data_home.join("xdg-desktop-portal"));
    roots.extend(data_dirs.iter().map(|d| d.join("xdg-desktop-portal")));
    roots.push(PathBuf::from("/usr/share/xdg-desktop-portal"));
    let mut out: Vec<PathBuf> = Vec::new();
    for r in roots {
        for d in desktops {
            out.push(r.join(format!("{d}-portals.conf")));
        }
        out.push(r.join("portals.conf"));
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.clone()));
    out
}

/// The user's own config file Luma writes: for the session's first desktop,
/// so it outranks every other file.
pub fn user_portal_conf(config_home: &Path, desktops: &[String]) -> PathBuf {
    let dir = config_home.join("xdg-desktop-portal");
    match desktops.first() {
        Some(d) => dir.join(format!("{d}-portals.conf")),
        None => dir.join("portals.conf"),
    }
}

/// Backend that answers Open and Save dialogs according to `conf`.
pub fn chooser_backend(conf: &str) -> Option<String> {
    let secs = sections(conf);
    value_of(&secs, "preferred", CHOOSER_IFACE)
        .or_else(|| value_of(&secs, "preferred", "default"))
        .and_then(|v| v.split(';').map(str::trim).find(|s| !s.is_empty()).map(str::to_string))
}

/// Configuration that sends Open and Save dialogs to `backend` and leaves
/// every other portal as `base` had it. Without a base, `fallback_default`
/// keeps the other portals where the system would have put them.
pub fn with_chooser(base: Option<&str>, backend: Option<&str>, fallback_default: &str) -> String {
    let mut secs = sections(base.unwrap_or(""));
    if base.is_none() && backend.is_some() {
        secs = vec![Section { name: None, lines: vec![MARKER.to_string()] }];
        set_key(&mut secs, "preferred", "default", Some(fallback_default));
    }
    set_key(&mut secs, "preferred", CHOOSER_IFACE, backend);
    render(&secs)
}

/// Whether a `.portal` file says it serves one of `desktops` (`UseIn=`).
pub fn portal_used_in(portal_file: &str, desktops: &[String]) -> bool {
    let secs = sections(portal_file);
    value_of(&secs, "portal", "UseIn")
        .is_some_and(|v| v.split(';').map(|s| s.trim().to_ascii_lowercase()).any(|s| desktops.contains(&s)))
}

/// The `default=` value that picks the same portals the system would pick
/// with no configuration: those made for this desktop, then any.
pub fn fallback_default(matching: &[String]) -> String {
    let mut v: Vec<&str> = matching.iter().map(String::as_str).filter(|n| *n != PORTAL_BACKEND).collect();
    v.push("*");
    v.join(";")
}

// ---- generated files -------------------------------------------------------

/// A path as one argument of a D-Bus service or desktop file `Exec=` line.
pub fn exec_arg(path: &Path) -> String {
    let s = path.to_string_lossy();
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c)) {
        return s.into_owned();
    }
    let mut q = String::from("\"");
    for c in s.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            q.push('\\');
        }
        q.push(c);
    }
    q.push('"');
    q
}

/// D-Bus activation file: the bus starts `exec args` when `name` is wanted.
pub fn dbus_service(name: &str, exec: &Path, args: &str) -> String {
    format!("{MARKER}\n[D-BUS Service]\nName={name}\nExec={} {args}\n", exec_arg(exec))
}

/// The program a service file from `dbus_service` starts.
pub fn service_program(text: &str) -> Option<PathBuf> {
    let exec = text.lines().find_map(|l| l.strip_prefix("Exec="))?;
    shell_words::split(exec).ok()?.into_iter().next().map(PathBuf::from)
}

/// Contents of `luma.portal`, the file `xdg-desktop-portal` finds backends by.
/// No `UseIn=`: it is only used where a portals.conf picks it.
pub fn portal_file() -> String {
    format!("[portal]\nDBusName={PORTAL_BUS_NAME}\nInterfaces={CHOOSER_IFACE};\n")
}

/// Session environment that sends GTK and Firefox file dialogs through the
/// portal (Chromium-based apps and sandboxed apps already use it).
pub fn chooser_environment() -> String {
    format!(
        "{MARKER}: apps ask the desktop portal for Open and Save dialogs, which\n\
         # Luma answers. Switch it off in Luma's Settings, or delete this file.\n\
         GTK_USE_PORTAL=1\nGDK_DEBUG=portals\n"
    )
}

/// The variables `chooser_environment` sets.
pub const CHOOSER_ENV: [(&str, &str); 2] = [("GTK_USE_PORTAL", "1"), ("GDK_DEBUG", "portals")];

/// A minimal desktop entry for a Luma that was not installed (an AppImage or
/// a bare binary), so desktops can open folders with it.
pub fn desktop_entry(exec: &Path) -> String {
    format!(
        "{MARKER}\n[Desktop Entry]\nType=Application\nName=Luma\nGenericName=Files\nComment=Browse and manage files\n\
         Exec={} %U\nIcon=dev.ridom.Luma\nTerminal=false\nCategories=GTK;System;FileTools;FileManager;\n\
         MimeType=inode/directory;\nStartupNotify=true\nStartupWMClass=dev.ridom.Luma\n",
        exec_arg(exec)
    )
}

pub fn is_ours(text: &str) -> bool {
    text.lines().any(|l| l.starts_with(MARKER))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_files_name_their_program() {
        for p in ["/usr/bin/luma", "/home/me/My Apps/luma $1.AppImage"] {
            assert_eq!(service_program(&dbus_service("a.b", Path::new(p), "--portal")), Some(PathBuf::from(p)));
        }
        assert_eq!(service_program("[D-BUS Service]\n"), None);
    }

    #[test]
    fn default_is_set_and_the_rest_kept() {
        let before = "[Default Applications]\ntext/plain=org.gnome.TextEditor.desktop\ninode/directory=org.gnome.Nautilus.desktop;\n\n[Added Associations]\ninode/directory=org.gnome.Nautilus.desktop;code.desktop;\n";
        let after = with_default(before, FOLDER_MIME, Some(DESKTOP_ID));
        assert_eq!(default_for(&after, FOLDER_MIME).as_deref(), Some(DESKTOP_ID));
        assert_eq!(default_for(&after, "text/plain").as_deref(), Some("org.gnome.TextEditor.desktop"));
        assert!(after.contains(
            "[Added Associations]\ninode/directory=dev.ridom.Luma.desktop;org.gnome.Nautilus.desktop;code.desktop;\n"
        ));
        // Applying it twice changes nothing.
        assert_eq!(with_default(&after, FOLDER_MIME, Some(DESKTOP_ID)), after);
    }

    #[test]
    fn default_in_an_empty_file_and_removed_again() {
        let after = with_default("", FOLDER_MIME, Some(DESKTOP_ID));
        assert_eq!(default_for(&after, FOLDER_MIME).as_deref(), Some(DESKTOP_ID));
        let back = with_default(&after, FOLDER_MIME, None);
        assert_eq!(default_for(&back, FOLDER_MIME), None);
        let restored = with_default(&after, FOLDER_MIME, Some("org.kde.dolphin.desktop"));
        assert_eq!(default_for(&restored, FOLDER_MIME).as_deref(), Some("org.kde.dolphin.desktop"));
    }

    #[test]
    fn comments_and_other_sections_survive() {
        let before = "# mine\n[Removed Associations]\nimage/png=foo.desktop;\n";
        let after = with_default(before, FOLDER_MIME, Some(DESKTOP_ID));
        assert!(
            after.starts_with("# mine\n[Removed Associations]\nimage/png=foo.desktop;\n\n[Default Applications]\n")
        );
    }

    #[test]
    fn desktops_are_lowercased_and_split() {
        assert_eq!(desktops("KDE:Plasma"), ["kde", "plasma"]);
        assert_eq!(desktops(""), Vec::<String>::new());
        assert_eq!(desktops("../evil:GNOME"), ["gnome"]);
    }

    #[test]
    fn portal_conf_search_order() {
        let c = portal_conf_candidates(
            Path::new("/h/.config"),
            &[PathBuf::from("/etc/xdg")],
            Path::new("/h/.local/share"),
            &[PathBuf::from("/usr/share")],
            &["hyprland".into()],
        );
        assert_eq!(c[0], Path::new("/h/.config/xdg-desktop-portal/hyprland-portals.conf"));
        assert_eq!(c[1], Path::new("/h/.config/xdg-desktop-portal/portals.conf"));
        assert_eq!(c[2], Path::new("/etc/xdg/xdg-desktop-portal/hyprland-portals.conf"));
        assert_eq!(c.last().unwrap(), Path::new("/usr/share/xdg-desktop-portal/portals.conf"));
        // /usr/share appears once even though it is in XDG_DATA_DIRS too.
        let n = c.iter().filter(|p| p.starts_with("/usr/share")).count();
        assert_eq!(n, 2);
    }

    #[test]
    fn chooser_is_added_to_the_systems_choice() {
        let sys = "[preferred]\ndefault=hyprland;gtk\n";
        let mine = with_chooser(Some(sys), Some(PORTAL_BACKEND), "*");
        assert_eq!(chooser_backend(&mine).as_deref(), Some("luma"));
        assert!(mine.contains("default=hyprland;gtk\n"));
        assert_eq!(chooser_backend(sys).as_deref(), Some("hyprland"));
        // Switched off again: the key goes, the rest stays.
        let off = with_chooser(Some(&mine), None, "*");
        assert_eq!(off, sys);
    }

    #[test]
    fn chooser_without_any_config_keeps_other_portals() {
        let mine = with_chooser(None, Some(PORTAL_BACKEND), &fallback_default(&["gnome".into(), "gtk".into()]));
        assert!(is_ours(&mine));
        assert!(mine.contains("[preferred]\ndefault=gnome;gtk;*\norg.freedesktop.impl.portal.FileChooser=luma\n"));
    }

    #[test]
    fn use_in_matches_case_insensitively() {
        let p = "[portal]\nDBusName=x\nUseIn=gnome;KDE\n";
        assert!(portal_used_in(p, &["kde".into()]));
        assert!(!portal_used_in(p, &["hyprland".into()]));
        assert!(!portal_used_in(&portal_file(), &["gnome".into()]));
    }

    #[test]
    fn exec_paths_are_quoted_when_needed() {
        assert_eq!(exec_arg(Path::new("/usr/bin/luma")), "/usr/bin/luma");
        assert_eq!(exec_arg(Path::new("/home/a b/Luma$1.AppImage")), "\"/home/a b/Luma\\$1.AppImage\"");
        let s = dbus_service(PORTAL_BUS_NAME, Path::new("/usr/bin/luma"), "--portal");
        assert!(s.ends_with("Name=org.freedesktop.impl.portal.desktop.luma\nExec=/usr/bin/luma --portal\n"));
        assert!(is_ours(&s));
        assert!(!is_ours("[D-BUS Service]\nName=x\n"));
    }

    #[test]
    fn shipped_portal_files_match() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("data");
        assert_eq!(std::fs::read_to_string(root.join("luma.portal")).unwrap(), portal_file());
        let service = std::fs::read_to_string(root.join(format!("{PORTAL_BUS_NAME}.service"))).unwrap();
        assert!(service.contains(&format!("Name={PORTAL_BUS_NAME}\n")));
        assert!(service.contains("Exec=/usr/bin/luma --portal\n"));
    }
}
