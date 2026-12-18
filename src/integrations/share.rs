//! Where files can be sent, found from what this computer has when the menu
//! opens: phones reachable through KDE Connect, Bluetooth, LocalSend,
//! Telegram and the default mail app. Nothing is listed that is not installed.

use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gtk::{gio, gio::prelude::*, glib};

use crate::core::diskmgr::{
    Runner,
    exec::{CmdSpec, StdRunner},
};

/// One entry of the Share menu. `key` is what the menu action carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub key: String,
    pub label: String,
    pub section: &'static str,
    /// Shown but not clickable (an explanation, such as no phone nearby).
    pub enabled: bool,
}

/// How a share is carried out.
pub enum Send {
    /// Start a program and let it show its own window.
    Spawn(Vec<String>),
    /// Run a program and wait: the result is worth a message.
    Wait { argv: Vec<String>, done: String },
    /// Open an app with the files, as its launcher entry describes.
    Launch(gio::AppInfo),
}

/// Apps that take files on their command line to send them.
const LAUNCH_APPS: &[(&str, &str, &[&str])] = &[(
    "localsend",
    "LocalSend",
    &["localsend.desktop", "org.localsend.localsend_app.desktop", "localsend_app.desktop"],
)];

const TELEGRAM: &[&str] = &["Telegram", "telegram-desktop"];
const BLUETOOTH: &[&str] = &["blueman-sendto", "bluetooth-sendto"];

/// Phones KDE Connect can reach now: (id, name). Updated in the background.
static DEVICES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
static REFRESHING: AtomicBool = AtomicBool::new(false);

fn program(names: &[&str]) -> Option<PathBuf> {
    names.iter().find_map(glib::find_program_in_path)
}

/// `kdeconnect-cli --list-available --id-name-only`: "id name" per line.
pub fn parse_devices(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (id, name) = l.trim().split_once(' ')?;
            // Device ids are long (32 hex digits, or a UUID with underscores), so a
            // summary such as "0 devices found" is not taken for one.
            let ok = id.len() >= 8 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            ok.then(|| (id.to_string(), name.trim().to_string()))
        })
        .collect()
}

/// Ask KDE Connect which phones are reachable, without blocking. The menu
/// shows the last answer, so a phone that just came in range shows up the
/// next time it opens.
pub fn refresh_devices() {
    let Some(cli) = program(&["kdeconnect-cli"]) else { return };
    if REFRESHING.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = std::thread::Builder::new().name("fm-share-devices".into()).spawn(move || {
        let cmd = CmdSpec::user([cli.to_string_lossy().into_owned(), "-a".into(), "--id-name-only".into()]);
        let out = StdRunner { timeout: Duration::from_secs(5) }.run(&cmd, &AtomicBool::new(false));
        let devices = out.ok().filter(|o| o.success()).map(|o| parse_devices(&o.stdout)).unwrap_or_default();
        if let Ok(mut d) = DEVICES.lock() {
            *d = devices;
        }
        REFRESHING.store(false, Ordering::Release);
    });
    if spawned.is_err() {
        REFRESHING.store(false, Ordering::Release);
    }
}

fn devices() -> Vec<(String, String)> {
    DEVICES.lock().map(|d| d.clone()).unwrap_or_default()
}

fn launch_app(ids: &[&str]) -> Option<gio::AppInfo> {
    let apps = gio::AppInfo::all();
    ids.iter().find_map(|id| apps.iter().find(|a| a.id().as_deref() == Some(*id)).cloned())
}

/// Whether the launcher entry `id` is a mail program. A browser that handles
/// `mailto:` links for webmail cannot take attachments, so it does not count.
fn is_mail_client(id: &str) -> bool {
    let dirs = std::iter::once(glib::user_data_dir()).chain(glib::system_data_dirs());
    dirs.filter_map(|d| std::fs::read_to_string(d.join("applications").join(id)).ok()).next().is_some_and(|t| {
        t.lines().any(|l| l.strip_prefix("Categories=").is_some_and(|c| c.split(';').any(|c| c == "Email")))
    })
}

/// Everything files can be sent to right now. Main thread (app lookups).
pub fn targets() -> Vec<Target> {
    refresh_devices();
    let t = |key: String, label: String, section| Target { key, label, section, enabled: true };
    let mut out = vec![];
    if program(&["kdeconnect-cli"]).is_some() {
        let phones = devices();
        if phones.is_empty() {
            out.push(Target {
                key: String::new(),
                label: "No phone nearby (KDE Connect)".into(),
                section: "Phones",
                enabled: false,
            });
        }
        for (id, name) in phones {
            out.push(t(format!("kdeconnect:{id}"), name, "Phones"));
        }
    }
    if program(BLUETOOTH).is_some() {
        out.push(t("bluetooth".into(), "Bluetooth…".into(), "Nearby"));
    }
    for (key, label, ids) in LAUNCH_APPS {
        if launch_app(ids).is_some() {
            out.push(t((*key).into(), format!("{label}…"), "Nearby"));
        }
    }
    if program(TELEGRAM).is_some() {
        out.push(t("telegram".into(), "Telegram…".into(), "Apps"));
    }
    if program(&["xdg-email"]).is_some()
        && let Some(mail) = gio::AppInfo::default_for_uri_scheme("mailto")
        && mail.id().is_some_and(|id| is_mail_client(&id))
    {
        out.push(t("email".into(), format!("Email ({})…", mail.display_name()), "Apps"));
    }
    out
}

fn strings(paths: &[PathBuf]) -> impl Iterator<Item = String> + '_ {
    paths.iter().map(|p| p.to_string_lossy().into_owned())
}

/// How to send `paths` to the target behind `key`; `None` if it is gone.
pub fn send(key: &str, paths: &[PathBuf]) -> Option<Send> {
    let path = |names: &[&str]| program(names).map(|p| p.to_string_lossy().into_owned());
    if let Some(id) = key.strip_prefix("kdeconnect:") {
        let name = devices().into_iter().find(|(d, _)| d == id).map(|(_, n)| n).unwrap_or_else(|| "the phone".into());
        let mut argv = vec![path(&["kdeconnect-cli"])?, "-d".into(), id.to_string()];
        for p in strings(paths) {
            argv.extend(["--share".to_string(), p]);
        }
        return Some(Send::Wait { argv, done: format!("Sent to {name}") });
    }
    if let Some((_, _, ids)) = LAUNCH_APPS.iter().find(|(k, _, _)| *k == key) {
        return launch_app(ids).map(Send::Launch);
    }
    let argv: Vec<String> = match key {
        "bluetooth" => [path(BLUETOOTH)?].into_iter().chain(strings(paths)).collect(),
        // Every path after -sendpath is taken as a file to send.
        "telegram" => [path(TELEGRAM)?, "-sendpath".into()].into_iter().chain(strings(paths)).collect(),
        "email" => {
            let mut v = vec![path(&["xdg-email"])?];
            for p in strings(paths) {
                v.extend(["--attach".to_string(), p]);
            }
            v
        }
        _ => return None,
    };
    Some(Send::Spawn(argv))
}

/// Open `app` with the files.
pub fn launch(app: &gio::AppInfo, paths: &[PathBuf]) -> Result<(), String> {
    let files: Vec<gio::File> = paths.iter().map(|p| gio::File::for_path(Path::new(p))).collect();
    app.launch(&files, None::<&gio::AppLaunchContext>).map_err(|e| e.message().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_list_parsing() {
        let d = parse_devices("f0a2dec50c65482cac82bfc57674901f Galaxy M35 5G\n\nbad;id1234 x\n_abc_1234_ Pixel\n");
        assert_eq!(
            d,
            [
                ("f0a2dec50c65482cac82bfc57674901f".into(), "Galaxy M35 5G".into()),
                ("_abc_1234_".into(), "Pixel".into())
            ]
        );
        assert!(parse_devices("0 devices found\n").is_empty());
    }

    #[test]
    fn unknown_targets_do_nothing() {
        assert!(send("nope", &[PathBuf::from("/tmp/a")]).is_none());
        assert!(send("", &[]).is_none());
    }
}
