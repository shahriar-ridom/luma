//! Where files can be sent, found from what this computer has when the menu
//! opens: phones reachable through KDE Connect, Zorin Connect or GSConnect,
//! Bluetooth, LocalSend, Telegram and the default mail app. Nothing is listed
//! that is not installed.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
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
    /// Hand the files to a phone through Zorin Connect or GSConnect.
    Phone { service: &'static ShellConnect, object: String, name: String },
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

/// KDE Connect for GNOME Shell. Zorin Connect is GSConnect under another
/// name, so both answer the same D-Bus calls.
#[derive(Debug, PartialEq, Eq)]
pub struct ShellConnect {
    pub label: &'static str,
    key: &'static str,
    bus_name: &'static str,
    path: &'static str,
    device_iface: &'static str,
}

const SHELL_CONNECT: &[ShellConnect] = &[
    ShellConnect {
        label: "Zorin Connect",
        key: "zorinconnect:",
        bus_name: "org.gnome.Shell.Extensions.ZorinConnect",
        path: "/org/gnome/Shell/Extensions/ZorinConnect",
        device_iface: "org.gnome.Shell.Extensions.ZorinConnect.Device",
    },
    ShellConnect {
        label: "GSConnect",
        key: "gsconnect:",
        bus_name: "org.gnome.Shell.Extensions.GSConnect",
        path: "/org/gnome/Shell/Extensions/GSConnect",
        device_iface: "org.gnome.Shell.Extensions.GSConnect.Device",
    },
];

/// What was found last: the services running here, and the phones in reach
/// as (menu key, name).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Phones {
    services: Vec<&'static str>,
    list: Vec<(String, String)>,
}

static PHONES: Mutex<Phones> = Mutex::new(Phones { services: Vec::new(), list: Vec::new() });
static REFRESHING: AtomicBool = AtomicBool::new(false);
/// How long opening the menu may wait for the phones. They normally answer in
/// about 10 ms; a service that is still starting shows up the next time.
const MENU_WAIT: Duration = Duration::from_millis(250);

fn program(names: &[&str]) -> Option<PathBuf> {
    names.iter().find_map(glib::find_program_in_path)
}

/// `kdeconnect-cli --list-available --id-name-only`: "id name" per line.
pub fn parse_devices(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (id, name) = l.trim().split_once(' ')?;
            // Device ids are long (32 hex digits, or a UUID with dashes or
            // underscores), so a summary such as "0 devices found" is not taken for one.
            let ok = id.len() >= 8 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
            ok.then(|| (id.to_string(), name.trim().to_string()))
        })
        .collect()
}

/// Phones KDE Connect can reach. When there are none it is asked to look
/// again: after sleep, or on another network, it can miss a phone for good.
fn kde_connect_phones(cli: &Path) -> Vec<(String, String)> {
    let run = |args: &[&str]| {
        let argv = std::iter::once(cli.to_string_lossy().into_owned()).chain(args.iter().map(|a| a.to_string()));
        let runner = StdRunner { timeout: Duration::from_secs(5) };
        runner.run(&CmdSpec::user(argv), &AtomicBool::new(false)).ok().filter(|o| o.success()).map(|o| o.stdout)
    };
    let found = parse_devices(&run(&["-a", "--id-name-only"]).unwrap_or_default());
    if found.is_empty() {
        run(&["--refresh"]);
    }
    found.into_iter().map(|(id, name)| (format!("kdeconnect:{id}"), name)).collect()
}

/// Paired phones that are connected now, from an `ObjectManager` answer.
fn parse_shell_phones(service: &ShellConnect, reply: &glib::Variant) -> Vec<(String, String)> {
    type Objects = HashMap<glib::variant::ObjectPath, HashMap<String, HashMap<String, glib::Variant>>>;
    let Some((objects,)) = reply.get::<(Objects,)>() else { return vec![] };
    let mut out: Vec<_> = objects
        .into_iter()
        .filter_map(|(path, ifaces)| {
            let d = ifaces.get(service.device_iface)?;
            let on = |k: &str| d.get(k).and_then(|v| v.get::<bool>()).unwrap_or(false);
            let name = d.get("Name")?.get::<String>()?;
            (on("Connected") && on("Paired")).then(|| (format!("{}{}", service.key, path.as_str()), name))
        })
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// The phones of one GNOME Shell service; `None` when it is not running.
fn shell_phones(bus: &gio::DBusConnection, service: &ShellConnect) -> Option<Vec<(String, String)>> {
    let reply = bus
        .call_sync(
            Some(service.bus_name),
            service.path,
            "org.freedesktop.DBus.ObjectManager",
            "GetManagedObjects",
            None,
            None,
            // The shell extension starts its service; Luma only asks a running one.
            gio::DBusCallFlags::NO_AUTO_START,
            1000,
            gio::Cancellable::NONE,
        )
        .ok()?;
    Some(parse_shell_phones(service, &reply))
}

/// Look for phones in the background. The answer goes to [`PHONES`], and
/// through the returned channel to a caller that wants to wait for it. `None`
/// when a look is already under way.
fn look_for_phones() -> Option<mpsc::Receiver<()>> {
    if REFRESHING.swap(true, Ordering::AcqRel) {
        return None;
    }
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new().name("fm-share-devices".into()).spawn(move || {
        let mut found = Phones::default();
        if let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
            for s in SHELL_CONNECT {
                if let Some(list) = shell_phones(&bus, s) {
                    found.services.push(s.label);
                    found.list.extend(list);
                }
            }
        }
        if let Some(cli) = program(&["kdeconnect-cli"]) {
            found.services.push("KDE Connect");
            found.list.extend(kde_connect_phones(&cli));
        }
        if let Ok(mut p) = PHONES.lock() {
            *p = found;
        }
        REFRESHING.store(false, Ordering::Release);
        let _ = tx.send(());
    });
    if spawned.is_err() {
        REFRESHING.store(false, Ordering::Release);
        return None;
    }
    Some(rx)
}

/// Look for phones without waiting, so their service is up and connected by
/// the time a menu opens.
pub fn refresh_devices() {
    look_for_phones();
}

fn phones() -> Phones {
    PHONES.lock().map(|p| p.clone()).unwrap_or_default()
}

/// The phones in reach now. The menu is built once, so showing an earlier
/// answer listed no phone until the menu had been opened a second time.
fn phones_now() -> Phones {
    if let Some(rx) = look_for_phones() {
        let _ = rx.recv_timeout(MENU_WAIT);
    }
    phones()
}

fn phone_targets(found: Phones) -> Vec<Target> {
    if found.list.is_empty() && !found.services.is_empty() {
        return vec![Target {
            key: String::new(),
            label: format!("No phone nearby ({})", found.services.join(", ")),
            section: "Phones",
            enabled: false,
        }];
    }
    found.list.into_iter().map(|(key, label)| Target { key, label, section: "Phones", enabled: true }).collect()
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
    let t = |key: String, label: String, section| Target { key, label, section, enabled: true };
    let mut out = phone_targets(phones_now());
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
    let phone_name =
        || phones().list.into_iter().find(|(k, _)| k == key).map(|(_, n)| n).unwrap_or_else(|| "the phone".into());
    if let Some(id) = key.strip_prefix("kdeconnect:") {
        let mut argv = vec![path(&["kdeconnect-cli"])?, "-d".into(), id.to_string()];
        for p in strings(paths) {
            argv.extend(["--share".to_string(), p]);
        }
        return Some(Send::Wait { argv, done: format!("Sent to {}", phone_name()) });
    }
    for service in SHELL_CONNECT {
        if let Some(object) = key.strip_prefix(service.key) {
            let ours = object.strip_prefix(service.path).is_some_and(|rest| rest.starts_with('/'));
            return (ours && glib::Variant::is_object_path(object)).then(|| Send::Phone {
                service,
                object: object.to_string(),
                name: phone_name(),
            });
        }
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

/// Ask `service` to send `paths` to its phone at `object`. It takes the files
/// over and shows the transfer itself, so this returns once they are accepted.
pub fn send_to_phone(service: &ShellConnect, object: &str, paths: &[PathBuf]) -> Result<(), String> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).map_err(|e| e.message().to_string())?;
    for p in paths {
        // shareFile(uri, open it on the phone)
        let file = (gio::File::for_path(p).uri().to_string(), false).to_variant();
        let args = ("shareFile", vec![file], HashMap::<String, glib::Variant>::new()).to_variant();
        bus.call_sync(
            Some(service.bus_name),
            object,
            "org.gtk.Actions",
            "Activate",
            Some(&args),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            5000,
            gio::Cancellable::NONE,
        )
        .map_err(|_| format!("{} did not answer", service.label))?;
    }
    Ok(())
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
        // Ids of other KDE Connect apps are UUIDs with dashes.
        let d = parse_devices("0f3c9a52-7d1e-4b7a-9c55-1f2e3d4c5b6a Zorin PC\n");
        assert_eq!(d, [("0f3c9a52-7d1e-4b7a-9c55-1f2e3d4c5b6a".into(), "Zorin PC".into())]);
    }

    /// A `GetManagedObjects` answer as Zorin Connect sends it.
    fn zorin_reply() -> glib::Variant {
        let device = |id: &str, name: &str, connected: bool, paired: bool| {
            format!(
                "objectpath '/org/gnome/Shell/Extensions/ZorinConnect/Device/{id}': \
                 {{'org.gnome.Shell.Extensions.ZorinConnect.Device': {{'Name': <'{name}'>, \
                 'Connected': <{connected}>, 'Paired': <{paired}>}}}}"
            )
        };
        let text = format!(
            "({{{}, {}, {}}},)",
            device("a1", "Pixel", true, true),
            device("b2", "Asleep", false, true),
            device("c3", "Stranger", true, false)
        );
        glib::Variant::parse(glib::VariantTy::new("(a{oa{sa{sv}}})").ok(), &text).unwrap()
    }

    #[test]
    fn shell_phones_are_paired_and_connected() {
        let zorin = &SHELL_CONNECT[0];
        assert_eq!(
            parse_shell_phones(zorin, &zorin_reply()),
            [("zorinconnect:/org/gnome/Shell/Extensions/ZorinConnect/Device/a1".to_string(), "Pixel".to_string())]
        );
        assert!(parse_shell_phones(zorin, &("nonsense",).to_variant()).is_empty());
    }

    #[test]
    fn shell_phones_get_files_only_at_their_own_objects() {
        let files = [PathBuf::from("/tmp/a")];
        let key = "zorinconnect:/org/gnome/Shell/Extensions/ZorinConnect/Device/a1";
        assert!(matches!(send(key, &files), Some(Send::Phone { service, .. }) if service.label == "Zorin Connect"));
        assert!(send("zorinconnect:/org/other", &files).is_none());
        assert!(send("gsconnect:not a path", &files).is_none());
    }

    #[test]
    fn no_phone_is_explained_only_when_a_service_is_there() {
        assert!(phone_targets(Phones::default()).is_empty());
        let t = phone_targets(Phones { services: vec!["Zorin Connect"], list: vec![] });
        assert_eq!((t[0].label.as_str(), t[0].enabled), ("No phone nearby (Zorin Connect)", false));
        let t =
            phone_targets(Phones { services: vec!["KDE Connect"], list: vec![("kdeconnect:x".into(), "M35".into())] });
        assert_eq!((t.len(), t[0].label.as_str(), t[0].enabled), (1, "M35", true));
    }

    #[test]
    fn unknown_targets_do_nothing() {
        assert!(send("nope", &[PathBuf::from("/tmp/a")]).is_none());
        assert!(send("", &[]).is_none());
    }
}
