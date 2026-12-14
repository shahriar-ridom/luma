//! Self-update from GitHub releases. Everything here blocks: run it with
//! `gio::spawn_blocking` or on a thread, never on the GTK main thread.
//!
//! 1. `detect` works out how this copy was installed (AppImage, .deb, .rpm,
//!    pacman package, portable tarball, or something Luma can't update).
//! 2. `check` asks GitHub for the latest release.
//! 3. `download` fetches the matching release file and checks it against the
//!    release's `SHA256SUMS`.
//! 4. `install` hands it to the package manager through pkexec (the user is
//!    asked for their password), or replaces the AppImage or portable copy.
//! 5. `request_restart` + `restart_if_requested` start the new version once
//!    the app has quit.

use std::{
    ffi::OsString,
    fs,
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use sha2::{Digest, Sha256};

use crate::core::diskmgr::tools::trusted;
use crate::core::update::{
    Asset, CURRENT, Install, REPO, Release, assets_from_html, changelog_section, checksum_for, current,
    enabled_at_build, is_newer, tag_from_location,
};

/// The executable as started, before an update can replace it.
static LAUNCHED: OnceLock<Option<PathBuf>> = OnceLock::new();
/// Set by "Restart now"; read by `main` after the app has quit.
static RESTART: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Remember where Luma was started from. Call first thing in `main`.
pub fn remember_launch() {
    LAUNCHED.get_or_init(|| std::env::current_exe().ok().map(|p| strip_deleted(&p)));
}

fn launched() -> Option<PathBuf> {
    LAUNCHED.get_or_init(|| std::env::current_exe().ok().map(|p| strip_deleted(&p))).clone()
}

/// `/proc/self/exe` reads "/usr/bin/luma (deleted)" once a package replaced it.
fn strip_deleted(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    PathBuf::from(s.strip_suffix(" (deleted)").unwrap_or(&s).to_string())
}

/// How this copy of Luma was installed.
pub fn detect() -> Install {
    // Debug builds can try an install into a scratch place:
    // `LUMA_UPDATE_INSTALL=portable:/tmp/prefix` or `appimage:/tmp/luma.AppImage`.
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("LUMA_UPDATE_INSTALL") {
        match v.split_once(':') {
            Some(("portable", p)) => return Install::Portable { prefix: p.into() },
            Some(("appimage", p)) => return Install::AppImage(p.into()),
            _ => {}
        }
    }
    if !enabled_at_build() {
        return Install::Elsewhere("This copy of Luma gets updates from your distribution.");
    }
    if Path::new("/.flatpak-info").exists() {
        return Install::Elsewhere("Luma was installed with Flatpak. Update it from your software center.");
    }
    if std::env::var_os("SNAP").is_some() {
        return Install::Elsewhere("Luma was installed as a Snap, which updates itself.");
    }
    if let Some(img) = std::env::var_os("APPIMAGE").map(PathBuf::from)
        && img.is_absolute()
        && img.is_file()
    {
        return Install::AppImage(img);
    }
    let Some(exe) = launched() else {
        return Install::Elsewhere("Luma can't tell where it was installed.");
    };
    let dev = exe.components().any(|c| c.as_os_str() == "target")
        && exe.components().any(|c| c.as_os_str() == "debug" || c.as_os_str() == "release");
    if dev {
        return Install::Elsewhere("This is a development build. Update it with git and cargo.");
    }
    let owned = |tool: &str, args: &[&str]| {
        trusted(tool).is_some_and(|t| {
            Command::new(t)
                .args(args)
                .arg(&exe)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
    };
    if exe.starts_with("/usr") || exe.starts_with("/opt") {
        if owned("pacman", &["-Qqo"]) {
            return Install::Pacman;
        }
        if owned("dpkg-query", &["-S"]) {
            return Install::Deb;
        }
        if owned("rpm", &["-qf"]) {
            return Install::Rpm;
        }
    }
    match exe.parent().filter(|b| b.file_name().is_some_and(|n| n == "bin")).and_then(Path::parent) {
        // /usr belongs to the package manager, even when it doesn't know about Luma.
        Some(prefix) if prefix != Path::new("/usr") && prefix != Path::new("/") => {
            Install::Portable { prefix: prefix.to_path_buf() }
        }
        _ => Install::Elsewhere("Luma wasn’t installed by a package manager. Update it the way you installed it."),
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent(format!("Luma/{CURRENT} (+https://github.com/{REPO})"))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .http_status_as_error(false)
        .build()
        .into()
}

fn offline(e: ureq::Error) -> String {
    tracing::debug!("update request failed: {e}");
    "Can’t reach GitHub. Check your internet connection and try again.".into()
}

pub enum Check {
    UpToDate,
    Available(Box<Release>),
}

/// Ask GitHub for the newest stable release.
pub fn check() -> Result<Check, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let mut resp = agent()
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()
        .map_err(offline)?;
    match resp.status().as_u16() {
        200 => {}
        404 => return Ok(Check::UpToDate), // no release published yet
        403 | 429 => return check_pages(),
        s => return Err(format!("GitHub answered with an error ({s}). Try again later.")),
    }
    let text = resp.body_mut().with_config().limit(4 << 20).read_to_string().map_err(offline)?;
    let rel: Release =
        serde_json::from_str(&text).map_err(|e| format!("GitHub sent a release Luma can't read ({e})."))?;
    if rel.draft || rel.prerelease || !is_newer(rel.version(), &current()) {
        return Ok(Check::UpToDate);
    }
    Ok(Check::Available(Box::new(rel)))
}

/// The same check from GitHub's web pages, when the API's hourly allowance
/// for this address is used up.
fn check_pages() -> Result<Check, String> {
    let limited = || "GitHub is limiting update checks right now. Try again in an hour.".to_string();
    let agent = agent();
    let latest = format!("https://github.com/{REPO}/releases/latest");
    let resp = agent.get(&latest).config().max_redirects(0).build().call().map_err(offline)?;
    let location = resp.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or_default();
    let tag = match resp.status().as_u16() {
        301 | 302 | 303 | 307 | 308 => tag_from_location(location).ok_or_else(limited)?,
        404 => return Ok(Check::UpToDate),
        _ => return Err(limited()),
    };
    let version = tag.strip_prefix('v').unwrap_or(&tag).to_string();
    if !is_newer(&version, &current()) {
        return Ok(Check::UpToDate);
    }
    let text = |url: String| -> Result<String, String> {
        let mut r = agent.get(&url).call().map_err(offline)?;
        if r.status().as_u16() != 200 {
            return Err(limited());
        }
        r.body_mut().with_config().limit(8 << 20).read_to_string().map_err(offline)
    };
    let assets = assets_from_html(&text(format!("https://github.com/{REPO}/releases/expanded_assets/{tag}"))?, &tag);
    // Notes are a nicety: the release still installs without them.
    let changelog = text(format!("https://raw.githubusercontent.com/{REPO}/{tag}/CHANGELOG.md")).unwrap_or_default();
    let (body, published_at) = changelog_section(&changelog, &version).unzip();
    Ok(Check::Available(Box::new(Release {
        html_url: format!("https://github.com/{REPO}/releases/tag/{tag}"),
        tag_name: tag,
        body,
        published_at: published_at.flatten(),
        draft: false,
        prerelease: false,
        assets,
    })))
}

fn updates_dir() -> PathBuf {
    gtk::glib::user_cache_dir().join("luma").join("updates")
}

/// Remove what an earlier update left behind.
pub fn clean_downloads() {
    let _ = fs::remove_dir_all(updates_dir());
}

/// Download the release file for this installation into the cache and check
/// its SHA-256 against the release's `SHA256SUMS`. `progress(done, total)` is
/// called now and then; setting `cancel` stops the download.
pub fn download(
    rel: &Release,
    asset: &Asset,
    progress: impl Fn(u64, u64),
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let sums = rel.checksums().ok_or("This release has no checksums, so Luma won’t install it.")?;
    let agent = agent();
    let get = |url: &str| -> Result<ureq::http::Response<ureq::Body>, String> {
        let resp = agent.get(url).call().map_err(offline)?;
        match resp.status().as_u16() {
            200 => Ok(resp),
            s => Err(format!("The download failed: GitHub answered with an error ({s}).")),
        }
    };
    let text = get(&sums.browser_download_url)?.body_mut().with_config().limit(1 << 20).read_to_string();
    let text = text.map_err(offline)?;
    let want = checksum_for(&text, &asset.name).ok_or_else(|| {
        format!("“{}” isn’t listed in the release’s checksums, so Luma won’t install it.", asset.name)
    })?;

    let dir = updates_dir();
    clean_downloads();
    fs::create_dir_all(&dir).map_err(|e| format!("Can’t save the download: {e}"))?;
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    // Release names are plain, but never let one leave the folder.
    let file_name = Path::new(&asset.name).file_name().ok_or("The release file has an unusable name.")?;
    let dest = dir.join(file_name);
    let part = dir.join(format!("{}.part", asset.name));

    let mut resp = get(&asset.browser_download_url)?;
    let total = resp.body().content_length().unwrap_or(asset.size);
    // A little over the announced size; a generous cap when none was given.
    let cap = if total > 0 { total + (1 << 20) } else { 1 << 30 };
    let mut reader = resp.body_mut().with_config().limit(cap).reader();
    let mut out = fs::File::create(&part).map_err(|e| format!("Can’t save the download: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let (mut done, mut last) = (0u64, Instant::now());
    progress(0, total);
    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(out);
            let _ = fs::remove_file(&part);
            return Err(String::new());
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                let _ = fs::remove_file(&part);
                tracing::debug!("download interrupted: {e}");
                return Err("The download was interrupted. Check your connection and try again.".into());
            }
        };
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| format!("Can’t save the download: {e}"))?;
        done += n as u64;
        if last.elapsed() >= Duration::from_millis(100) {
            progress(done, total);
            last = Instant::now();
        }
    }
    out.sync_all().map_err(|e| format!("Can’t save the download: {e}"))?;
    drop(out);
    progress(done, total);
    let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != want {
        let _ = fs::remove_file(&part);
        return Err("The download doesn’t match the release’s checksum, so it wasn’t installed. Try again.".into());
    }
    fs::rename(&part, &dest).map_err(|e| format!("Can’t save the download: {e}"))?;
    Ok(dest)
}

/// Install a downloaded, verified release file.
pub fn install(how: &Install, file: &Path, version: &str) -> Result<(), String> {
    match how {
        Install::AppImage(target) => replace_appimage(file, target),
        Install::Portable { prefix } => install_portable(file, prefix, version),
        Install::Deb => {
            if let Some(apt) = trusted("apt-get") {
                as_admin(&apt, &["install".into(), "-y".into(), file.into()])
            } else {
                let dpkg = trusted("dpkg").ok_or("Neither apt-get nor dpkg was found.")?;
                as_admin(&dpkg, &["-i".into(), file.into()])
            }
        }
        Install::Rpm => {
            if let Some(dnf) = trusted("dnf") {
                as_admin(&dnf, &["install".into(), "-y".into(), file.into()])
            } else if let Some(zypper) = trusted("zypper") {
                let args = ["--non-interactive".into(), "install".into(), "--allow-unsigned-rpm".into(), file.into()];
                as_admin(&zypper, &args)
            } else {
                let rpm = trusted("rpm").ok_or("Neither dnf nor rpm was found.")?;
                as_admin(&rpm, &["-U".into(), file.into()])
            }
        }
        Install::Pacman => {
            let pacman = trusted("pacman").ok_or("pacman wasn’t found.")?;
            as_admin(&pacman, &["-U".into(), "--noconfirm".into(), file.into()])
        }
        Install::Elsewhere(why) => Err((*why).to_string()),
    }
}

/// Run a program as root through pkexec, which asks the user for their password.
fn as_admin(program: &Path, args: &[OsString]) -> Result<(), String> {
    let pkexec = trusted("pkexec")
        .ok_or("Installing needs pkexec (polkit), which isn’t installed. Install the downloaded package yourself.")?;
    let out = Command::new(pkexec)
        .arg(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Can’t start pkexec: {e}"))?;
    match out.status.code() {
        Some(0) => Ok(()),
        // pkexec: 126 = the password prompt was dismissed, 127 = not authorized.
        Some(126) => Err(String::new()),
        Some(127) => {
            Err("Luma wasn’t allowed to install the update. Is a password prompt (polkit agent) running?".into())
        }
        _ => Err(failure(&program.to_string_lossy(), &out.stderr, &out.stdout)),
    }
}

/// "pacman couldn’t install the update: <the last lines it printed>"
fn failure(program: &str, stderr: &[u8], stdout: &[u8]) -> String {
    let name = Path::new(program).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let text = if stderr.iter().any(|b| !b.is_ascii_whitespace()) { stderr } else { stdout };
    let text = String::from_utf8_lossy(text);
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(3)..].join("\n");
    if tail.is_empty() {
        format!("{name} couldn’t install the update.")
    } else {
        format!("{name} couldn’t install the update:\n{tail}")
    }
}

/// Swap the AppImage for the new one. The running copy keeps working from its
/// old file until Luma restarts.
fn replace_appimage(new: &Path, target: &Path) -> Result<(), String> {
    let dir = target.parent().ok_or("The AppImage’s folder is unknown.")?;
    let tmp = dir.join(".luma-update.AppImage");
    let direct = fs::copy(new, &tmp)
        .and_then(|_| fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)))
        .and_then(|_| fs::rename(&tmp, target));
    match direct {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            let _ = fs::remove_file(&tmp);
            // A folder only root can write to (/opt): `install` replaces the file
            // without touching the running copy.
            let install = trusted("install").ok_or("Can’t replace the AppImage: its folder is read-only.")?;
            as_admin(&install, &["-m".into(), "0755".into(), new.into(), target.into()])
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(format!("Can’t replace the AppImage: {e}"))
        }
    }
}

/// Unpack the portable tarball and run its own `install.sh` for the same prefix.
fn install_portable(tarball: &Path, prefix: &Path, version: &str) -> Result<(), String> {
    let tar = trusted("tar").ok_or("tar wasn’t found.")?;
    let dir = tarball.parent().ok_or("The download folder is unknown.")?.join("unpacked");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).map_err(|e| format!("Can’t unpack the update: {e}"))?;
    let out = Command::new(&tar)
        .arg("-xzf")
        .arg(tarball)
        .arg("-C")
        .arg(&dir)
        .arg("--no-same-owner")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Can’t start tar: {e}"))?;
    if !out.status.success() {
        return Err(failure("tar", &out.stderr, &out.stdout));
    }
    let script = dir.join(format!("luma-{version}-{}-linux", std::env::consts::ARCH)).join("install.sh");
    if !script.is_file() {
        return Err("The update has no install script.".into());
    }
    let args: [OsString; 2] = ["--prefix".into(), prefix.into()];
    let writable = nix::unistd::access(&prefix.join("bin"), nix::unistd::AccessFlags::W_OK).is_ok();
    if writable {
        // Rename the new binary over the running one first: older install
        // scripts copy onto it, which fails while it runs ("Text file busy").
        let bin = prefix.join("bin");
        let new_bin = script.with_file_name("bin").join("luma");
        let tmp = bin.join(".luma.new");
        fs::copy(&new_bin, &tmp)
            .and_then(|_| fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)))
            .and_then(|_| fs::rename(&tmp, bin.join("luma")))
            .map_err(|e| format!("Can’t replace Luma in {}: {e}", bin.display()))?;
        let out = Command::new(&script)
            .args(&args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("Can’t run the install script: {e}"))?;
        if out.status.success() { Ok(()) } else { Err(failure("install.sh", &out.stderr, &out.stdout)) }
    } else {
        as_admin(&script, &args)
    }
}

/// Start the new version after the app quits.
pub fn request_restart(how: &Install) {
    let target = match how {
        Install::AppImage(p) => Some(p.clone()),
        _ => launched(),
    };
    *RESTART.lock().unwrap_or_else(|e| e.into_inner()) = target;
}

/// Called by `main` once the app has quit: replace this process with the new version.
pub fn restart_if_requested() {
    let Some(target) = RESTART.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new(&target);
    // The old AppImage's runtime pointed variables into its own mount; the new
    // one sets them again.
    if let Some(appdir) = std::env::var_os("APPDIR").filter(|d| !d.is_empty()) {
        let appdir = appdir.to_string_lossy().into_owned();
        for (k, v) in std::env::vars_os() {
            if v.to_string_lossy().contains(&appdir) {
                cmd.env_remove(k);
            }
        }
        for k in ["APPDIR", "APPIMAGE", "ARGV0", "OWD"] {
            cmd.env_remove(k);
        }
    }
    let err = cmd.exec();
    tracing::warn!("couldn’t restart {}: {err}", target.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleted_executables_are_named_by_their_path() {
        assert_eq!(strip_deleted(Path::new("/usr/bin/luma (deleted)")), PathBuf::from("/usr/bin/luma"));
        assert_eq!(strip_deleted(Path::new("/usr/bin/luma")), PathBuf::from("/usr/bin/luma"));
    }

    #[test]
    fn install_failures_quote_the_last_lines() {
        let err = failure("/usr/bin/pacman", b"one\ntwo\n\nthree\nfour\n", b"");
        assert_eq!(err, "pacman couldn’t install the update:\ntwo\nthree\nfour");
        assert_eq!(failure("/usr/bin/dnf", b"  ", b""), "dnf couldn’t install the update.");
        assert_eq!(failure("/usr/bin/dnf", b"", b"out"), "dnf couldn’t install the update:\nout");
    }

    /// Real network: `cargo test live_update -- --ignored`. Downloads the latest
    /// release's portable tarball, checks it and installs it into a scratch prefix.
    #[test]
    #[ignore]
    fn live_update_into_a_scratch_prefix() {
        let check = check().expect("GitHub reachable");
        let rel = match check {
            Check::Available(r) => *r,
            Check::UpToDate => panic!("run with LUMA_UPDATE_FROM=0.0.1"),
        };
        let prefix = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-tmp/update-prefix");
        let _ = fs::remove_dir_all(&prefix);
        fs::create_dir_all(prefix.join("bin")).unwrap();
        // A running copy: the install must rename over it, not write into it.
        fs::copy("/bin/sleep", prefix.join("bin/luma")).unwrap();
        let mut running = Command::new(prefix.join("bin/luma")).arg("30").spawn().unwrap();
        let how = Install::Portable { prefix: prefix.clone() };
        let asset = rel.asset_for(&how, std::env::consts::ARCH).expect("tarball in release").clone();
        let seen = std::cell::Cell::new(0u64);
        let file = download(&rel, &asset, |d, _| seen.set(d), &AtomicBool::new(false)).expect("download");
        assert_eq!(seen.get(), fs::metadata(&file).unwrap().len());
        install(&how, &file, rel.version()).expect("install");
        let out = Command::new(prefix.join("bin/luma")).arg("--cleanup-run").arg("--help").output().unwrap();
        let _ = running.kill();
        let _ = running.wait();
        assert!(prefix.join("share/applications/dev.ridom.Luma.desktop").is_file());
        assert!(fs::metadata(prefix.join("bin/luma")).unwrap().len() > 1_000_000, "{out:?}");
    }

    #[test]
    fn an_unreachable_server_reads_plainly() {
        let rel: Release = serde_json::from_str(
            r#"{"tag_name":"v9.9.9","html_url":"","assets":[{"name":"SHA256SUMS","browser_download_url":"http://127.0.0.1:9/x"}]}"#,
        )
        .unwrap();
        let asset = Asset { name: "x".into(), browser_download_url: "http://127.0.0.1:9/y".into(), size: 1 };
        // Port 9 refuses: the error is a plain sentence, not a ureq dump.
        let err = download(&rel, &asset, |_, _| {}, &AtomicBool::new(false)).unwrap_err();
        assert!(err.starts_with("Can’t reach GitHub"), "{err}");
    }

    #[test]
    fn a_development_build_is_not_updated() {
        // Tests run from target/debug/deps.
        assert!(matches!(detect(), Install::Elsewhere(_)) || std::env::var_os("APPIMAGE").is_some());
    }
}
