//! Makes Luma the default file manager, and the app that answers Open and
//! Save dialogs, on any desktop. Every function here blocks on the disk or
//! on short-lived helper programs: call them from `gio::spawn_blocking`.
//!
//! What goes into each file is decided in `core::default_apps`. Files Luma
//! writes carry a marker line; switching something off removes only those,
//! and puts back what Luma replaced.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use gtk::{gio, glib, prelude::*};

use crate::core::default_apps::{self as da, DESKTOP_ID, FILE_MANAGER1, FOLDER_MIME, PORTAL_BUS_NAME};
use crate::core::diskmgr::{headless::write_atomic, tools::ToolSet};

/// Where things live for this user and session.
pub struct Env {
    config_home: PathBuf,
    config_dirs: Vec<PathBuf>,
    data_home: PathBuf,
    data_dirs: Vec<PathBuf>,
    desktops: Vec<String>,
    /// Where `xdg-desktop-portal` finds `.portal` files.
    portal_dir: PathBuf,
}

impl Env {
    pub fn current() -> Self {
        let dirs = |v: Vec<PathBuf>| v.into_iter().filter(|p| p.is_absolute()).collect::<Vec<_>>();
        Self {
            config_home: glib::user_config_dir(),
            config_dirs: dirs(glib::system_config_dirs()),
            data_home: glib::user_data_dir(),
            data_dirs: dirs(glib::system_data_dirs()),
            desktops: da::desktops(&std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default()),
            portal_dir: std::env::var_os("XDG_DESKTOP_PORTAL_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/usr/share/xdg-desktop-portal/portals")),
        }
    }

    fn portal_file(&self) -> PathBuf {
        self.portal_dir.join(format!("{}.portal", da::PORTAL_BACKEND))
    }

    fn user_services(&self) -> PathBuf {
        self.data_home.join("dbus-1").join("services")
    }

    fn env_file(&self) -> PathBuf {
        self.config_home.join("environment.d").join("60-luma-file-chooser.conf")
    }

    fn user_portal_conf(&self) -> PathBuf {
        da::user_portal_conf(&self.config_home, &self.desktops)
    }

    /// The portals.conf `xdg-desktop-portal` reads now, if any.
    fn active_portal_conf(&self) -> Option<PathBuf> {
        da::portal_conf_candidates(
            &self.config_home,
            &self.config_dirs,
            &self.data_home,
            &self.data_dirs,
            &self.desktops,
        )
        .into_iter()
        .find(|p| p.is_file())
    }

    /// The service file a package installed for `name`, if any.
    fn system_service(&self, name: &str) -> Option<PathBuf> {
        (self.data_dirs.iter().cloned())
            .chain([PathBuf::from("/usr/share"), PathBuf::from("/usr/local/share")])
            .map(|d| d.join("dbus-1/services").join(format!("{name}.service")))
            .find(|p| p.is_file())
    }

    /// Whether some services folder already starts `name` on demand.
    fn service_known(&self, name: &str) -> bool {
        self.user_services().join(format!("{name}.service")).is_file() || self.system_service(name).is_some()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// Folders open in Luma.
    pub file_manager: bool,
    /// Open and Save dialogs are Luma's.
    pub chooser: bool,
    /// `luma.portal` is installed where `xdg-desktop-portal` finds it.
    pub portal_installed: bool,
}

/// Whether a desktop file with this id is installed.
fn app_exists(id: &str) -> bool {
    gio::AppInfo::all().iter().any(|a| a.id().as_deref() == Some(id))
}

/// The desktop file other apps open folders with now.
pub fn current_default() -> Option<String> {
    gio::AppInfo::default_for_type(FOLDER_MIME, false).and_then(|a| a.id()).map(|s| s.to_string())
}

pub fn status() -> Status {
    let env = Env::current();
    Status {
        file_manager: current_default().as_deref() == Some(DESKTOP_ID),
        chooser: env
            .active_portal_conf()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|t| da::chooser_backend(&t))
            .as_deref()
            == Some(da::PORTAL_BACKEND),
        portal_installed: env.portal_file().is_file(),
    }
}

/// The program to start Luma with: the AppImage itself when run from one
/// (its mounted copy disappears on exit), otherwise this binary.
fn exe() -> Result<PathBuf, String> {
    if let Some(a) = std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file()) {
        return Ok(a);
    }
    std::env::current_exe().map_err(|e| format!("Could not find Luma’s own program: {e}"))
}

/// Write `text`, following a symlinked file (dotfile managers link these).
fn write(path: &Path, text: &str) -> Result<(), String> {
    let real = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    write_atomic(&real, text).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

fn remove_if_ours(path: &Path) {
    if fs::read_to_string(path).is_ok_and(|t| da::is_ours(&t)) {
        let _ = fs::remove_file(path);
    }
}

/// Tell the session bus to re-read its service files.
fn reload_bus() {
    if let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        let _ = conn.call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "ReloadConfig",
            None,
            None,
            gio::DBusCallFlags::NONE,
            2000,
            gio::Cancellable::NONE,
        );
    }
}

/// A desktop entry for Luma must exist for `mimeapps.list` to point at it.
/// Packages install one; a bare binary or AppImage gets one in the user's
/// applications folder.
fn ensure_desktop_entry(env: &Env) -> Result<(), String> {
    if app_exists(DESKTOP_ID) {
        return Ok(());
    }
    let dir = env.data_home.join("applications");
    write(&dir.join(DESKTOP_ID), &da::desktop_entry(&exe()?))?;
    // The desktop database is only a cache; desktops find the file without it.
    if let Some(prog) = ["/usr/bin/update-desktop-database", "/bin/update-desktop-database"]
        .into_iter()
        .map(Path::new)
        .find(|p| p.is_file())
    {
        let _ = Command::new(prog).arg(&dir).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    Ok(())
}

/// Bring the service files Luma wrote for this user up to date.
///
/// They name one program and win over a package's own. Written by a copy that
/// ran from a download or a build folder, they went on starting that copy
/// after Luma was installed or updated: Open and Save dialogs stayed at the
/// old version for good. Files Luma didn't write are left alone.
pub fn refresh_services() {
    if let Ok(exe) = exe()
        && refresh_services_in(&Env::current(), &exe)
    {
        reload_bus();
    }
}

/// `refresh_services` for the Luma at `exe`; whether anything changed.
fn refresh_services_in(env: &Env, exe: &Path) -> bool {
    let mut changed = false;
    for (name, args) in [(PORTAL_BUS_NAME, "--portal"), (FILE_MANAGER1, "--gapplication-service")] {
        let path = env.user_services().join(format!("{name}.service"));
        let Some(text) = fs::read_to_string(&path).ok().filter(|t| da::is_ours(t)) else { continue };
        let Some(named) = da::service_program(&text).filter(|p| p != exe) else { continue };
        // Only the installed Luma takes over from another copy that still
        // works, or trying out a build would switch the dialogs to it.
        let packaged = env.system_service(PORTAL_BUS_NAME).and_then(|p| fs::read_to_string(p).ok());
        let installed = packaged.as_deref().and_then(da::service_program).as_deref() == Some(exe);
        if installed && name == PORTAL_BUS_NAME {
            changed |= fs::remove_file(&path).is_ok();
        } else if installed || !named.is_file() {
            changed |= write(&path, &da::dbus_service(name, exe, args)).is_ok();
        }
    }
    changed
}

/// Make Luma open folders and answer "Show in folder" (`on`), or hand both
/// back to `restore` (the previous default, when known).
pub fn set_file_manager(on: bool, restore: Option<&str>) -> Result<(), String> {
    let env = Env::current();
    if on {
        ensure_desktop_entry(&env)?;
    }
    let restore = restore.filter(|id| *id != DESKTOP_ID && app_exists(id));
    let paths = da::mimeapps_paths(&env.config_home, &env.desktops);
    let plain = paths.last().cloned();
    for p in &paths {
        let text = fs::read_to_string(p).unwrap_or_default();
        let current = da::default_for(&text, FOLDER_MIME);
        let new = if on {
            // Desktop-specific lists only matter where they name a default;
            // the plain list always gets ours.
            if current.is_none() && Some(p) != plain.as_ref() {
                continue;
            }
            da::with_default(&text, FOLDER_MIME, Some(DESKTOP_ID))
        } else {
            if current.as_deref() != Some(DESKTOP_ID) {
                continue;
            }
            da::with_default(&text, FOLDER_MIME, restore)
        };
        if new != text {
            write(p, &new)?;
        }
    }

    // "Show in folder" starts Luma when no file manager is running.
    let service = env.user_services().join(format!("{FILE_MANAGER1}.service"));
    if on {
        let existing = fs::read_to_string(&service).ok();
        if existing.as_deref().is_none_or(da::is_ours) {
            write(&service, &da::dbus_service(FILE_MANAGER1, &exe()?, "--gapplication-service"))?;
        }
    } else {
        remove_if_ours(&service);
    }
    reload_bus();
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub enum ChooserError {
    /// `luma.portal` is missing from the system portal folder.
    NeedsSetup,
    Failed(String),
}

/// What switching the dialogs on or off still needs.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ChooserOutcome {
    /// The portal could not be restarted here; the change applies at the next sign-in.
    pub needs_relogin: bool,
}

/// Restart `xdg-desktop-portal` so it reads its configuration again. Apps
/// that are running reconnect on their next dialog.
fn restart_portal(tools: &ToolSet) -> bool {
    let Some(systemctl) = tools.path("systemctl") else { return false };
    Command::new(systemctl)
        .args(["--user", "try-restart", "xdg-desktop-portal.service"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Put the dialog variables into the running session too, so apps started
/// from now on (by the desktop or over D-Bus) already use the portal.
fn session_env(tools: &ToolSet, on: bool) {
    if let Some(systemctl) = tools.path("systemctl") {
        let mut c = Command::new(systemctl);
        c.arg("--user");
        if on {
            c.arg("set-environment").args(da::CHOOSER_ENV.iter().map(|(k, v)| format!("{k}={v}")));
        } else {
            c.arg("unset-environment").args(da::CHOOSER_ENV.iter().map(|(k, _)| *k));
        }
        let _ = c.stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    if on && let Some(prog) = tools.path("dbus-update-activation-environment") {
        let _ = Command::new(prog)
            .args(da::CHOOSER_ENV.iter().map(|(k, v)| format!("{k}={v}")))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn backup_of(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".before-luma");
    PathBuf::from(s)
}

/// The `default=` the system would use without any configuration.
fn system_portals(env: &Env) -> String {
    let mut matching: Vec<String> = fs::read_dir(&env.portal_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let name = p.file_stem()?.to_str()?.to_string();
            (p.extension()? == "portal" && da::portal_used_in(&fs::read_to_string(&p).ok()?, &env.desktops))
                .then_some(name)
        })
        .collect();
    matching.sort();
    da::fallback_default(&matching)
}

/// Make Open and Save dialogs from other apps Luma's (`on`), or give them back.
pub fn set_chooser(on: bool) -> Result<ChooserOutcome, ChooserError> {
    let env = Env::current();
    let tools = ToolSet::detect();
    let fail = ChooserError::Failed;
    let target = env.user_portal_conf();
    if on {
        if !env.portal_file().is_file() {
            return Err(ChooserError::NeedsSetup);
        }
        // Packages start the backend through a system service file; a bare
        // binary or AppImage needs the user's own.
        if !env.service_known(PORTAL_BUS_NAME) {
            write(
                &env.user_services().join(format!("{PORTAL_BUS_NAME}.service")),
                &da::dbus_service(PORTAL_BUS_NAME, &exe().map_err(fail)?, "--portal"),
            )
            .map_err(fail)?;
            reload_bus();
        }
        let active = env.active_portal_conf();
        let base = active.as_ref().and_then(|p| fs::read_to_string(p).ok());
        let own = fs::read_to_string(&target).ok();
        let text = match own {
            // The user's own file: keep a copy, then add the one line.
            Some(t) if !da::is_ours(&t) => {
                let b = backup_of(&target);
                if !b.exists() {
                    fs::copy(&target, &b).map_err(|e| fail(format!("Could not back up {}: {e}", target.display())))?;
                }
                da::with_chooser(Some(&t), Some(da::PORTAL_BACKEND), "*")
            }
            Some(t) => da::with_chooser(Some(&t), Some(da::PORTAL_BACKEND), "*"),
            // A new file, based on the one in effect, so nothing else moves.
            None => {
                let body = da::with_chooser(base.as_deref(), Some(da::PORTAL_BACKEND), &system_portals(&env));
                if da::is_ours(&body) { body } else { format!("{}\n{body}", da::MARKER) }
            }
        };
        write(&target, &text).map_err(fail)?;
        write(&env.env_file(), &da::chooser_environment()).map_err(fail)?;
    } else {
        match fs::read_to_string(&target) {
            Ok(t) if da::is_ours(&t) => {
                let _ = fs::remove_file(&target);
            }
            Ok(t) => {
                let b = backup_of(&target);
                if b.is_file() {
                    fs::rename(&b, &target)
                        .map_err(|e| fail(format!("Could not restore {}: {e}", target.display())))?;
                } else {
                    write(&target, &da::with_chooser(Some(&t), None, "*")).map_err(fail)?;
                }
            }
            Err(_) => {}
        }
        remove_if_ours(&env.env_file());
    }
    session_env(&tools, on);
    Ok(ChooserOutcome { needs_relogin: !restart_portal(&tools) })
}

/// Install `luma.portal` system-wide, the one file this needs that only an
/// administrator can add. pkexec asks for the password; nothing runs as
/// root without it.
pub fn install_portal_file() -> Result<(), String> {
    let env = Env::current();
    let tools = ToolSet::detect();
    let (Some(pkexec), Some(install)) = (tools.path("pkexec"), tools.path("install")) else {
        return Err(format!(
            "pkexec is not available. Ask an administrator to install Luma from a package, or to copy luma.portal to {}.",
            env.portal_dir.display()
        ));
    };
    // A private folder, so nobody can swap the file before it is copied.
    let dir = glib::user_runtime_dir().join("luma");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    let src = dir.join("luma.portal");
    fs::write(&src, da::portal_file()).map_err(|e| e.to_string())?;
    let out = Command::new(pkexec)
        .arg(install)
        .args(["-D", "-m", "0644"])
        .arg(&src)
        .arg(env.portal_file())
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string());
    let _ = fs::remove_file(&src);
    let out = out?;
    match out.status.code() {
        Some(0) => Ok(()),
        // pkexec: 126 = the password dialog was dismissed, 127 = not authorised.
        Some(126) | Some(127) => Err("Setup was cancelled.".into()),
        _ => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A user's and a system's data folder, with Luma packaged at `/usr/bin/luma`.
    fn env(name: &str) -> Env {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-tmp/default-fm").join(name);
        let _ = fs::remove_dir_all(&root);
        let sys = root.join("sys/dbus-1/services");
        fs::create_dir_all(&sys).unwrap();
        fs::create_dir_all(root.join("user/dbus-1/services")).unwrap();
        fs::write(
            sys.join(format!("{PORTAL_BUS_NAME}.service")),
            format!("[D-BUS Service]\nName={PORTAL_BUS_NAME}\nExec=/usr/bin/luma --portal\n"),
        )
        .unwrap();
        Env {
            config_home: root.join("config"),
            config_dirs: vec![],
            data_home: root.join("user"),
            data_dirs: vec![root.join("sys")],
            desktops: vec![],
            portal_dir: root.join("portals"),
        }
    }

    #[test]
    fn an_installed_luma_replaces_old_copies() {
        let e = env("installed");
        let (portal, fm) = (
            e.user_services().join(format!("{PORTAL_BUS_NAME}.service")),
            e.user_services().join(format!("{FILE_MANAGER1}.service")),
        );
        // A copy that still exists, as a build folder's would.
        let old = std::env::current_exe().unwrap();
        fs::write(&portal, da::dbus_service(PORTAL_BUS_NAME, &old, "--portal")).unwrap();
        fs::write(&fm, da::dbus_service(FILE_MANAGER1, &old, "--gapplication-service")).unwrap();
        // Another build doesn't take over while the old copy works.
        assert!(!refresh_services_in(&e, Path::new("/tmp/build/luma")));
        assert!(refresh_services_in(&e, Path::new("/usr/bin/luma")));
        assert!(!portal.exists(), "the package's own file does the job");
        let program = da::service_program(&fs::read_to_string(&fm).unwrap());
        assert_eq!(program, Some(PathBuf::from("/usr/bin/luma")));
        assert!(!refresh_services_in(&e, Path::new("/usr/bin/luma")), "nothing left to do");
    }

    #[test]
    fn only_lumas_own_files_are_touched() {
        let e = env("foreign");
        let p = e.user_services().join(format!("{PORTAL_BUS_NAME}.service"));
        let text = "[D-BUS Service]\nExec=/gone/luma --portal\n";
        fs::write(&p, text).unwrap();
        assert!(!refresh_services_in(&e, Path::new("/usr/bin/luma")));
        assert_eq!(fs::read_to_string(&p).unwrap(), text);
        // A copy that is gone is replaced by whichever Luma runs.
        fs::write(&p, da::dbus_service(PORTAL_BUS_NAME, Path::new("/gone/luma"), "--portal")).unwrap();
        assert!(refresh_services_in(&e, Path::new("/tmp/build/luma")));
        assert!(fs::read_to_string(&p).unwrap().contains("Exec=/tmp/build/luma --portal"));
    }
}
