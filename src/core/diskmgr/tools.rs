//! Which optional helper programs exist. The UI hides what it cannot run.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// Everything the disk manager may call. Resolved to an absolute path so what
/// runs is what was detected.
pub const KNOWN: &[&str] = &[
    "smartctl",
    "pkexec",
    "systemctl",
    "journalctl",
    "btrfs",
    "fsck",
    "xfs_repair",
    "lsblk",
    "flatpak",
    "pacman",
    "apt-get",
    "dnf",
    "zypper",
    "apk",
    "xbps-remove",
    "find",
    "paccache",
    "snap",
    "install",
    "dbus-update-activation-environment",
];

/// Programs that cleanup runs as the current user only. They may live
/// anywhere on `$PATH` (rustup in `~/.cargo/bin`, for instance), because
/// nothing found this way is ever run with administrator rights: the pkexec
/// runner only accepts programs from [`ToolSet::detect`].
pub const USER_KNOWN: &[&str] = &["flatpak", "docker", "podman", "ollama", "rustup", "snap"];

/// Where the tools are looked up, in this order. Only system folders, never
/// `$PATH`: several of these run as root through pkexec (and pkexec itself
/// asks for the password), so a copy in a user-writable folder such as
/// `~/.local/bin` must not be picked up.
const SYSTEM_DIRS: &[&str] = &[
    "/usr/local/sbin",
    "/usr/local/bin",
    "/usr/sbin",
    "/usr/bin",
    "/sbin",
    "/bin",
    // NixOS
    "/run/current-system/sw/bin",
];

#[derive(Clone, Debug, Default)]
pub struct ToolSet {
    found: BTreeMap<String, PathBuf>,
}

impl ToolSet {
    pub fn detect() -> Self {
        let dirs: Vec<PathBuf> = SYSTEM_DIRS.iter().map(PathBuf::from).collect();
        let found = KNOWN.iter().filter_map(|n| find_trusted(&dirs, n).map(|p| ((*n).to_string(), p))).collect();
        Self { found }
    }

    /// Any executable in `dirs`, with no ownership check: for tests.
    #[cfg(test)]
    pub fn detect_in(dirs: &[PathBuf], names: &[&str]) -> Self {
        let found = names.iter().filter_map(|n| find_in(dirs, n).map(|p| ((*n).to_string(), p))).collect();
        Self { found }
    }

    /// [`USER_KNOWN`] programs from `$PATH` and the usual per-user folders,
    /// for commands run as the user. Never pass this set to the pkexec runner.
    pub fn detect_user() -> Self {
        let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).filter(|d| d.is_absolute()).collect())
            .unwrap_or_default();
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            dirs.push(home.join(".cargo/bin"));
            dirs.push(home.join(".local/bin"));
        }
        dirs.extend(SYSTEM_DIRS.iter().map(PathBuf::from));
        let found =
            USER_KNOWN.iter().filter_map(|n| find_executable(&dirs, n).map(|p| ((*n).to_string(), p))).collect();
        Self { found }
    }

    pub fn has(&self, name: &str) -> bool {
        self.found.contains_key(name)
    }

    pub fn path(&self, name: &str) -> Option<&Path> {
        self.found.get(name).map(PathBuf::as_path)
    }
}

/// One program from the system folders, held to the same rules as
/// `ToolSet::detect`: for callers outside the disk manager (updates).
pub fn trusted(name: &str) -> Option<PathBuf> {
    let dirs: Vec<PathBuf> = SYSTEM_DIRS.iter().map(PathBuf::from).collect();
    find_trusted(&dirs, name)
}

#[cfg(test)]
fn find_in(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    find_executable(dirs, name)
}

/// The first executable `name` in `dirs`, with no ownership check.
fn find_executable(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    dirs.iter()
        .map(|d| d.join(name))
        .find(|p| std::fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false))
}

/// The first `name` in `dirs` that only root can change: the entry's own
/// folder (so a link there cannot be swapped) and the file it resolves to.
/// The unresolved path is returned, because some tools (busybox) go by the
/// name they were started as.
fn find_trusted(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(name)).find(|p| {
        let dir_ok = p.parent().and_then(|d| std::fs::metadata(d).ok()).is_some_and(|d| root_only(&d));
        dir_ok && std::fs::canonicalize(p).is_ok_and(|real| is_trusted(&real))
    })
}

fn root_only(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    m.uid() == 0 && m.mode() & 0o022 == 0
}

/// An executable that only root can change: the file and its folder are owned
/// by root and writable by nobody else.
fn is_trusted(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Ok(file) = std::fs::metadata(path) else { return false };
    let dir_ok = path.parent().and_then(|d| std::fs::metadata(d).ok()).is_some_and(|d| root_only(&d));
    file.is_file() && file.permissions().mode() & 0o111 != 0 && root_only(&file) && dir_ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{MetadataExt, PermissionsExt},
    };

    fn tmp(name: &str) -> PathBuf {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-tmp/diskmgr-tools").join(name);
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn system_tools_are_trusted() {
        // `sh` is root-owned in a system folder on every supported distribution.
        let sh = find_trusted(&SYSTEM_DIRS.iter().map(PathBuf::from).collect::<Vec<_>>(), "sh").unwrap();
        assert!(sh.is_absolute() && is_trusted(&sh), "{}", sh.display());
    }

    #[test]
    fn writable_or_user_owned_tools_are_not_trusted() {
        let d = tmp("trust");
        let tool = d.join("pkexec");
        fs::write(&tool, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
        if fs::metadata(&tool).unwrap().uid() != 0 {
            // Owned by the current user, like anything in ~/.local/bin.
            assert!(!is_trusted(&tool));
            assert!(find_trusted(std::slice::from_ref(&d), "pkexec").is_none());
        }
        // Writable by others: never trusted, whoever owns it.
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(!is_trusted(&tool));
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&d, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(!is_trusted(&tool), "a folder others can write to lets them swap the file");
        fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn finds_only_executables() {
        let d = tmp("exec");
        fs::write(d.join("smartctl"), "#!/bin/sh\n").unwrap();
        fs::set_permissions(d.join("smartctl"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(d.join("btrfs"), "not executable").unwrap();
        fs::set_permissions(d.join("btrfs"), fs::Permissions::from_mode(0o644)).unwrap();
        let t = ToolSet::detect_in(std::slice::from_ref(&d), &["smartctl", "btrfs", "fsck"]);
        assert!(t.has("smartctl"));
        assert_eq!(t.path("smartctl"), Some(d.join("smartctl").as_path()));
        assert!(!t.has("btrfs"));
    }
}
