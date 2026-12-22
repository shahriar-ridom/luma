//! Mount / unmount / eject helpers: GIO volumes, and plain block devices
//! through UDisks (`udisksctl`) for drives GIO does not list.

use gtk::gio::{self, prelude::*};
use std::path::{Path, PathBuf};

use crate::core::diskmgr::{Runner, ToolSet, devices as disks, exec::StdRunner};

/// How to get into a device.
#[derive(Clone)]
pub enum At {
    /// Mounted here.
    Folder(PathBuf),
    /// A volume GIO can mount.
    Volume(gio::Volume),
    /// A drive only UDisks can mount.
    Block(String),
}

/// One drive as the sidebar and the Open and Save dialogs list it.
#[derive(Clone)]
pub struct Device {
    pub name: String,
    pub icon: &'static str,
    pub at: At,
    /// Its device node, when known.
    pub node: Option<String>,
    /// The GIO mount, for ejecting. Drives GIO does not list have none.
    pub mount: Option<gio::Mount>,
}

/// The user's own partitions from `lsblk`. Empty if lsblk is missing.
fn block_volumes() -> Vec<disks::Volume> {
    let Some(cmd) = disks::lsblk_cmd(&ToolSet::detect()) else { return vec![] };
    let runner = StdRunner { timeout: std::time::Duration::from_secs(3) };
    match runner.run(&cmd, &std::sync::atomic::AtomicBool::new(false)) {
        Ok(o) if o.success() => disks::parse_lsblk(&o.stdout).map(|d| disks::data_volumes(&d)).unwrap_or_default(),
        _ => vec![],
    }
}

/// Every drive with files of the user's own, mounted or not. The system's own
/// drive is left out: both callers list it as "Computer".
pub fn devices(vm: &gio::VolumeMonitor) -> Vec<Device> {
    let node_of = |v: gio::Volume| v.identifier("unix-device").map(|d| d.to_string());
    let mut out = Vec::new();
    for m in vm.mounts().into_iter().filter(|m| !m.is_shadowed()) {
        let root = m.root();
        if let Some(p) = root.path().filter(|p| root.has_uri_scheme("file") && p != Path::new("/")) {
            out.push(Device {
                name: m.name().to_string(),
                icon: "luma-removable-symbolic",
                at: At::Folder(p),
                node: m.volume().and_then(node_of),
                mount: Some(m),
            });
        }
    }
    // Drives GIO does not list (fstab mounts, and every partition when no
    // UDisks volume monitor runs), mounted or not.
    let mut taken: Vec<String> = vec![];
    for m in vm.mounts() {
        taken.extend(m.root().path().map(|p| p.display().to_string()));
        taken.extend(m.volume().and_then(node_of));
    }
    taken.extend(vm.volumes().into_iter().filter_map(node_of));
    for v in block_volumes() {
        if taken.contains(&v.path) || v.mounts.iter().any(|m| taken.contains(m)) {
            continue;
        }
        out.push(Device {
            name: v.display_name(),
            icon: "luma-drive-symbolic",
            at: match v.mounts.first() {
                Some(m) => At::Folder(PathBuf::from(m)),
                None => At::Block(v.path.clone()),
            },
            node: Some(v.path),
            mount: None,
        });
    }
    for v in vm.volumes().into_iter().filter(|v| v.get_mount().is_none() && v.can_mount()) {
        out.push(Device {
            name: v.name().to_string(),
            icon: "luma-removable-symbolic",
            node: node_of(v.clone()),
            at: At::Volume(v),
            mount: None,
        });
    }
    out
}

fn op(parent: &gtk::Window) -> gio::MountOperation {
    // GTK's mount operation supplies the password / question dialogs.
    gtk::MountOperation::new(Some(parent)).upcast()
}

pub async fn mount_volume(parent: &gtk::Window, volume: &gio::Volume) -> Result<PathBuf, String> {
    let o = op(parent);
    if let Err(e) = volume.mount_future(gio::MountMountFlags::NONE, Some(&o)).await
        && !e.matches(gio::IOErrorEnum::AlreadyMounted)
    {
        return Err(e.message().to_string());
    }
    volume
        .get_mount()
        .and_then(|m| m.root().path())
        .ok_or_else(|| "Mounted, but no folder is available for this volume.".to_string())
}

/// Eject when the device supports it (powers down removable media), else unmount.
pub async fn unmount(parent: &gtk::Window, mount: &gio::Mount) -> Result<(), String> {
    let o = op(parent);
    let r = if mount.can_eject() {
        mount.eject_with_operation_future(gio::MountUnmountFlags::NONE, Some(&o)).await
    } else {
        mount.unmount_with_operation_future(gio::MountUnmountFlags::NONE, Some(&o)).await
    };
    r.map_err(|e| e.message().to_string())
}

/// Where `dev` is mounted now, from `/proc/self/mountinfo`.
fn mount_point_of(dev: &str) -> Option<PathBuf> {
    let real = std::fs::canonicalize(dev).ok()?;
    crate::services::storage::proc_mounts()
        .into_iter()
        .filter(|m| m.source.starts_with("/dev/") && std::fs::canonicalize(&m.source).ok().as_ref() == Some(&real))
        .min_by_key(|m| m.target.len())
        .map(|m| PathBuf::from(m.target))
}

/// Run `udisksctl <verb> -b <dev>`. UDisks asks for a password through the
/// desktop's polkit agent when the drive needs one (fstab drives do).
async fn udisksctl(verb: &str, dev: &str) -> Result<(), String> {
    if !dev.starts_with("/dev/") || dev.contains("..") {
        return Err(format!("{dev} is not a drive."));
    }
    let prog = crate::core::diskmgr::tools::trusted("udisksctl")
        .ok_or("Mounting drives needs UDisks (udisksctl), which is not installed.")?;
    let argv = [prog.as_os_str(), std::ffi::OsStr::new(verb), "-b".as_ref(), dev.as_ref()];
    let proc = gio::Subprocess::newv(&argv, gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE)
        .map_err(|e| e.message().to_string())?;
    let (_out, err) = proc.communicate_utf8_future(None).await.map_err(|e| e.message().to_string())?;
    if proc.is_successful() {
        return Ok(());
    }
    let err = err.map(|e| e.to_string()).unwrap_or_default();
    // "GDBus.Error:org.freedesktop.UDisks2.Error.NotAuthorizedDismissed: …": keep the part after the last colon.
    let msg = err.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    Err(if msg.contains("AlreadyMounted") {
        "AlreadyMounted".into()
    } else if msg.contains("NotAuthorized") {
        "Permission was not given.".into()
    } else {
        msg.rsplit_once(": ").map(|(_, m)| m).unwrap_or(msg).to_string()
    })
}

/// Mount a block device and return its folder.
pub async fn mount_block(dev: &str) -> Result<PathBuf, String> {
    match udisksctl("mount", dev).await {
        Ok(()) => {}
        Err(e) if e == "AlreadyMounted" => {}
        Err(e) => return Err(e),
    }
    mount_point_of(dev).ok_or_else(|| "Mounted, but no folder is available for this drive.".to_string())
}

pub async fn unmount_block(dev: &str) -> Result<(), String> {
    udisksctl("unmount", dev).await
}
