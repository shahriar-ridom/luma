//! Cleanups that need administrator rights, plus suggest-only advice.
//!
//! These never delete anything themselves. A root suggestion carries fixed
//! commands from [`RootAction`]; the interactive pkexec runner is the only
//! thing that can run them. Where the tool or pkexec is missing, only a
//! command to copy is given.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, SystemTime},
};

use crate::core::{
    diskmgr::{
        Action, CleanupProvider, CmdSpec, Env, Item, Outcome, Plan, Risk, Scope, Suggestion,
        distro::PackageManager,
        privileged::{self, COREDUMP_DAYS, COREDUMP_DIR, PACMAN_CACHE, RootAction},
        safety::PathPolicy,
    },
    metadata::dir_stats,
};

/// The journal is offered for trimming above this size; it is also the target.
const JOURNAL_KEEP_MB: u32 = 100;
/// Records older than this go with the time-based trim.
const JOURNAL_DAYS: u32 = 7;

fn ready(env: &Env, action: RootAction) -> Option<CmdSpec> {
    if env.tools.has("pkexec") { action.spec(&env.tools) } else { None }
}

/// The commands for the selected options, rebuilt from the environment: only
/// the label of an item is read, never anything else it claims.
fn option_plan(selection: &[Item], env: &Env, options: &[(&str, RootAction)]) -> Plan {
    let actions = options
        .iter()
        .filter(|(label, _)| selection.iter().any(|i| i.selected && i.label == *label))
        .filter_map(|(_, a)| ready(env, a.clone()))
        .map(Action::Exec)
        .collect();
    Plan { actions }
}

/// Runs commands only: any delete in a plan is refused (no allowed folders).
fn run_commands(plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
    super::execute(plan, env, cancel, progress, &PathPolicy::new(vec![], Duration::ZERO), false)
}

fn item(label: &str, bytes: u64) -> Item {
    Item { label: label.into(), path: None, bytes, selected: false }
}

struct RootSug<'a> {
    id: &'a str,
    title: String,
    detail: String,
    items: Vec<Item>,
    /// Can at least one item run here (tool and pkexec found)?
    runnable: bool,
    /// The command to show when nothing can run.
    fallback: Vec<String>,
    choice: bool,
}

impl RootSug<'_> {
    fn build(self) -> Vec<Suggestion> {
        if self.items.is_empty() {
            return vec![];
        }
        let est = if self.choice {
            self.items.iter().map(|i| i.bytes).max()
        } else {
            Some(self.items.iter().map(|i| i.bytes).sum())
        }
        .filter(|b| *b > 0);
        vec![if self.runnable {
            Suggestion {
                id: self.id.into(),
                title: self.title,
                detail: self.detail,
                est_bytes: est,
                risk: Risk::Review,
                scope: Scope::Root,
                items: self.items,
                hint: None,
                choice: self.choice,
            }
        } else {
            Suggestion {
                id: self.id.into(),
                title: self.title,
                detail: self.detail,
                est_bytes: est,
                risk: Risk::SuggestOnly,
                scope: Scope::User,
                items: vec![],
                hint: Some(self.fallback),
                choice: false,
            }
        }]
    }
}

fn sudo(prefix: &str, args: &[&str]) -> Vec<String> {
    ["sudo", prefix].iter().chain(args).map(|s| s.to_string()).collect()
}

/// The fallback for a fixed root action: `sudo` and the same arguments.
fn sudo_action(action: &RootAction) -> Vec<String> {
    let (prog, args) = action.command().unwrap_or_default();
    ["sudo".to_string(), prog.to_string()].into_iter().chain(args).collect()
}

/// Regular files directly in `dir` that pass `keep`, with their total size.
fn files_in(dir: &Path, keep: impl Fn(&fs::Metadata) -> bool) -> u64 {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| fs::symlink_metadata(e.path()).ok())
        .filter(|m| m.is_file() && keep(m))
        .map(|m| m.len())
        .sum()
}

fn older_than(m: &fs::Metadata, age: Duration) -> bool {
    m.modified().ok().and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|d| d > age)
}

// ---- package manager download cache ---------------------------------------

/// `pacman -Q`: "name version" per line, turned into the `name-version` keys
/// that package file names start with.
pub fn parse_pacman_installed(text: &str) -> HashSet<String> {
    text.lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            let (name, ver) = (w.next()?, w.next()?);
            w.next().is_none().then(|| format!("{name}-{ver}"))
        })
        .collect()
}

/// `name-version-rel` of a package file (or its `.sig`), without the
/// architecture and extension. `None` for anything that is not a package.
fn pacman_pkg_key(file: &str) -> Option<&str> {
    let base = file.strip_suffix(".sig").unwrap_or(file);
    let stem = &base[..base.find(".pkg.tar")?];
    stem.rsplit_once('-').map(|(key, _arch)| key)
}

/// Installed packages, or `None` if pacman could not say: an empty answer
/// would make the whole cache look removable.
fn pacman_installed(env: &Env, cancel: &AtomicBool) -> Option<HashSet<String>> {
    let out = env.runner.run(&CmdSpec::user(["pacman", "-Q"]), cancel).ok()?;
    let set = parse_pacman_installed(&out.stdout);
    (out.success() && !set.is_empty()).then_some(set)
}

/// Package files in `dir` (with signatures), split into what `pacman -Sc`
/// removes (not the installed version) and the total.
pub fn pacman_cache_bytes(dir: &Path, installed: &HashSet<String>) -> (u64, u64) {
    fs::read_dir(dir).into_iter().flatten().flatten().fold((0, 0), |(old, all), e| {
        let Some(md) = fs::symlink_metadata(e.path()).ok().filter(|m| m.is_file()) else { return (old, all) };
        let name = e.file_name();
        let Some(key) = name.to_str().and_then(pacman_pkg_key) else { return (old, all) };
        (old + if installed.contains(key) { 0 } else { md.len() }, all + md.len())
    })
}

/// The space a `paccache -d` dry run says it would save. `Some(0)` when it
/// found nothing, `None` when the output is not understood.
pub fn parse_paccache_saved(text: &str) -> Option<u64> {
    if text.contains("no candidate packages found") {
        return Some(0);
    }
    let rest = text.split("disk space saved:").nth(1)?;
    let rest = rest.trim_start();
    let end = rest.find(')').unwrap_or(rest.len());
    parse_size(&rest[..end])
}

/// "456.62 MiB", "1.2 GB", "12 B" and the like.
pub fn parse_size(text: &str) -> Option<u64> {
    let mut w = text.split_whitespace();
    let n: f64 = w.next()?.replace(',', ".").parse().ok()?;
    let mult: f64 = match w.next().unwrap_or("B") {
        "B" | "bytes" => 1.0,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        "TiB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    (n.is_finite() && n >= 0.0).then_some((n * mult) as u64)
}

fn paccache_saved(env: &Env, keep: u8, cancel: &AtomicBool) -> Option<u64> {
    let prog = env.tools.path("paccache")?;
    let argv = [prog.to_string_lossy().into_owned(), "-d".into(), format!("-k{keep}")];
    let out = env.runner.run(&CmdSpec::user(argv), cancel).ok()?;
    parse_paccache_saved(&format!("{}\n{}", out.stdout, out.stderr))
}

pub struct PkgCache {
    pub min_bytes: u64,
}

impl Default for PkgCache {
    fn default() -> Self {
        Self { min_bytes: 50 << 20 }
    }
}

const PAC_SC: &str = "Old versions and packages no longer installed";
const PAC_KEEP2: &str = "Keep only the 2 newest versions of each package";
const PAC_ALL: &str = "Every cached package";

fn pacman_options() -> [(&'static str, RootAction); 3] {
    [
        (PAC_SC, RootAction::PkgCacheClean(PackageManager::Pacman)),
        (PAC_KEEP2, RootAction::PacmanKeep { keep: 2 }),
        (PAC_ALL, RootAction::PacmanKeep { keep: 0 }),
    ]
}

fn cache_dir(env: &Env, pm: PackageManager) -> Option<PathBuf> {
    let rel = match pm {
        PackageManager::Pacman => "var/cache/pacman/pkg",
        PackageManager::Apt => "var/cache/apt/archives",
        PackageManager::Dnf => "var/cache/dnf",
        PackageManager::Zypper => "var/cache/zypp/packages",
        PackageManager::Apk => "var/cache/apk",
        PackageManager::Xbps => "var/cache/xbps",
        PackageManager::Portage | PackageManager::Unknown => return None,
    };
    Some(env.sys.join(rel))
}

impl PkgCache {
    fn scan_pacman(&self, env: &Env, dir: &Path, cancel: &AtomicBool) -> Vec<Suggestion> {
        let Some(installed) = pacman_installed(env, cancel) else { return vec![] };
        let (old, all) = pacman_cache_bytes(dir, &installed);
        if all < self.min_bytes {
            return vec![];
        }
        let mut items = vec![];
        if old > 0 {
            items.push(item(PAC_SC, old));
        }
        // paccache comes with pacman-contrib; without it only -Sc is offered.
        if ready(env, RootAction::PacmanKeep { keep: 2 }).is_some() {
            if let Some(b) = paccache_saved(env, 2, cancel).filter(|b| *b > 0) {
                items.push(item(PAC_KEEP2, b));
            }
            items.push(item(PAC_ALL, all));
        }
        let runnable = pacman_options().iter().any(|(_, a)| ready(env, a.clone()).is_some());
        if runnable && items.is_empty() {
            return vec![];
        }
        RootSug {
            id: "pkg-cache",
            title: "Package download cache".into(),
            detail: format!(
                "Downloaded pacman packages in {}. Removing every package means a reinstall or downgrade has to download it again.",
                dir.display()
            ),
            items: if runnable { items } else { vec![item(PAC_SC, old)] },
            runnable,
            fallback: sudo("pacman", &["-Sc", "--noconfirm"]),
            choice: true,
        }
        .build()
        .into_iter()
        .filter(|s| s.risk != Risk::SuggestOnly || old >= self.min_bytes)
        .collect()
    }
}

impl CleanupProvider for PkgCache {
    fn id(&self) -> &'static str {
        "pkg-cache"
    }

    fn available(&self, env: &Env) -> bool {
        cache_dir(env, env.distro.pm).is_some_and(|d| d.is_dir())
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let pm = env.distro.pm;
        let Some(dir) = cache_dir(env, pm) else { return vec![] };
        if pm == PackageManager::Pacman {
            return self.scan_pacman(env, &dir, cancel);
        }
        let bytes = dir_stats(&dir, cancel).bytes;
        if bytes < self.min_bytes {
            return vec![];
        }
        let action = RootAction::PkgCacheClean(pm);
        let label = format!("{} cache", pm.name());
        RootSug {
            id: "pkg-cache",
            title: "Package download cache".into(),
            detail: format!("Downloaded {} packages in {}.", pm.name(), dir.display()),
            items: vec![item(&label, bytes)],
            runnable: ready(env, action.clone()).is_some(),
            fallback: sudo_action(&action),
            choice: false,
        }
        .build()
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        let pm = env.distro.pm;
        if pm == PackageManager::Pacman {
            return option_plan(selection, env, &pacman_options());
        }
        // One item only: whatever it is called, it means "clean the cache".
        match ready(env, RootAction::PkgCacheClean(pm)) {
            Some(s) if selection.iter().any(|i| i.selected) => Plan { actions: vec![Action::Exec(s)] },
            _ => Plan::default(),
        }
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        run_commands(plan, env, cancel, progress)
    }
}

// ---- pacman's half-finished downloads ----------------------------------------

pub struct PacmanDownloads;

const DL_LABEL: &str = "Unfinished download folders";

fn download_dirs(env: &Env) -> Vec<PathBuf> {
    let dir = env.sys.join(PACMAN_CACHE.trim_start_matches('/'));
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("download-"))
        .filter(|e| fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_dir()))
        .map(|e| e.path())
        .collect();
    v.sort();
    v
}

/// pacman is running: its download folders are in use.
fn pacman_busy(env: &Env) -> bool {
    env.sys.join("var/lib/pacman/db.lck").exists()
}

impl CleanupProvider for PacmanDownloads {
    fn id(&self) -> &'static str {
        "pkg-downloads"
    }

    fn available(&self, env: &Env) -> bool {
        env.distro.pm == PackageManager::Pacman
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let dirs = download_dirs(env);
        if dirs.is_empty() || pacman_busy(env) {
            return vec![];
        }
        // pacman makes them readable to root only, so the size is often unknown.
        let bytes: u64 = dirs.iter().map(|d| dir_stats(d, cancel).bytes).sum();
        let action = RootAction::PacmanDownloadDirs;
        RootSug {
            id: "pkg-downloads",
            title: "Leftover pacman downloads".into(),
            detail: format!(
                "{} download-* folder{} left in {PACMAN_CACHE} by an interrupted update. pacman is not running, so nothing uses them.",
                dirs.len(),
                if dirs.len() == 1 { "" } else { "s" }
            ),
            items: vec![item(DL_LABEL, bytes)],
            runnable: ready(env, action.clone()).is_some(),
            fallback: sudo_action(&action),
            choice: false,
        }
        .build()
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        if download_dirs(env).is_empty() || pacman_busy(env) {
            return Plan::default();
        }
        option_plan(selection, env, &[(DL_LABEL, RootAction::PacmanDownloadDirs)])
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        run_commands(plan, env, cancel, progress)
    }
}

// ---- systemd journal --------------------------------------------------------

pub struct Journal;

const J_SIZE: &str = "Keep only the newest 100 MB";
const J_TIME: &str = "Remove records older than 7 days";

fn journal_options() -> [(&'static str, RootAction); 2] {
    [
        (J_SIZE, RootAction::JournalVacuum { max_mb: JOURNAL_KEEP_MB }),
        (J_TIME, RootAction::JournalVacuumTime { days: JOURNAL_DAYS }),
    ]
}

/// Journal files whose last record is older than `age`: what a time vacuum
/// removes (it only ever deletes whole archived files).
fn journal_older_than(dir: &Path, age: Duration) -> u64 {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_dir()))
        .map(|e| files_in(&e.path(), |m| older_than(m, age)))
        .sum::<u64>()
        + files_in(dir, |m| older_than(m, age))
}

impl CleanupProvider for Journal {
    fn id(&self) -> &'static str {
        "journal"
    }

    fn available(&self, env: &Env) -> bool {
        env.sys.join("var/log/journal").is_dir()
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let dir = env.sys.join("var/log/journal");
        let bytes = dir_stats(&dir, cancel).bytes;
        let keep = u64::from(JOURNAL_KEEP_MB) << 20;
        let mut items = vec![];
        if bytes > keep {
            items.push(item(J_SIZE, bytes - keep));
        }
        let old = journal_older_than(&dir, Duration::from_secs(u64::from(JOURNAL_DAYS) * 86400));
        if old > 0 {
            items.push(item(J_TIME, old));
        }
        let first = journal_options()[0].1.clone();
        RootSug {
            id: "journal",
            title: "System journal".into(),
            detail: "Old system log records. Pick a size or an age to keep; the newest records always stay.".into(),
            runnable: journal_options().iter().any(|(_, a)| ready(env, a.clone()).is_some()),
            items,
            fallback: sudo_action(&first),
            choice: true,
        }
        .build()
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        option_plan(selection, env, &journal_options())
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        run_commands(plan, env, cancel, progress)
    }
}

// ---- crash dumps -------------------------------------------------------------

pub struct Coredumps;

const CORE_OLD: &str = "Crash dumps older than 7 days";
const CORE_ALL: &str = "Every crash dump";

fn coredump_options() -> [(&'static str, RootAction); 2] {
    [(CORE_OLD, RootAction::CoredumpsPrune), (CORE_ALL, RootAction::CoredumpsPruneAll)]
}

fn coredump_dir(env: &Env) -> PathBuf {
    env.sys.join(COREDUMP_DIR.trim_start_matches('/'))
}

impl CleanupProvider for Coredumps {
    fn id(&self) -> &'static str {
        "coredumps"
    }

    fn available(&self, env: &Env) -> bool {
        coredump_dir(env).is_dir()
    }

    fn scan(&self, env: &Env, _cancel: &AtomicBool) -> Vec<Suggestion> {
        let dir = coredump_dir(env);
        let old = files_in(&dir, |m| older_than(m, Duration::from_secs(u64::from(COREDUMP_DAYS) * 86400)));
        let all = files_in(&dir, |_| true);
        let mut items = vec![];
        if old > 0 {
            items.push(item(CORE_OLD, old));
        }
        if all > old {
            items.push(item(CORE_ALL, all));
        }
        RootSug {
            id: "coredumps",
            title: "Crash dumps".into(),
            detail: "Saved memory of programs that crashed, kept for debugging.".into(),
            runnable: coredump_options().iter().any(|(_, a)| ready(env, a.clone()).is_some()),
            items,
            fallback: sudo_action(&RootAction::CoredumpsPrune),
            choice: true,
        }
        .build()
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        option_plan(selection, env, &coredump_options())
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        run_commands(plan, env, cancel, progress)
    }
}

// ---- orphaned packages ---------------------------------------------------------

pub struct Orphans;

/// `pacman -Qdtq`: one package name per line.
pub fn parse_pacman_orphans(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.contains(char::is_whitespace))
        .map(String::from)
        .collect()
}

/// `apt-get -s autoremove`: lines such as `Remv libfoo [1.2-3]`.
pub fn parse_apt_autoremove(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix("Remv "))
        .filter_map(|r| r.split_whitespace().next())
        .map(String::from)
        .collect()
}

/// `pacman -Qi`: installed size per package name.
pub fn parse_pacman_sizes(text: &str) -> Vec<(String, u64)> {
    let mut out = vec![];
    let mut name = None;
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        match k.trim() {
            "Name" => name = Some(v.trim().to_string()),
            "Installed Size" => {
                if let (Some(n), Some(b)) = (name.take(), parse_size(v.trim())) {
                    out.push((n, b));
                }
            }
            _ => {}
        }
    }
    out
}

fn pacman_orphans(env: &Env, cancel: &AtomicBool) -> Vec<String> {
    // `pacman -Qdtq` exits 1 when there are none, so only the output counts.
    env.runner
        .run(&CmdSpec::user(["pacman", "-Qdtq"]), cancel)
        .map(|o| parse_pacman_orphans(&o.stdout))
        .unwrap_or_default()
        .into_iter()
        .filter(|n| privileged::is_pkg_name(n))
        .collect()
}

const APT_LABEL: &str = "Packages apt marks as no longer needed";

impl CleanupProvider for Orphans {
    fn id(&self) -> &'static str {
        "orphans"
    }

    fn available(&self, env: &Env) -> bool {
        match env.distro.pm {
            PackageManager::Pacman => env.tools.has("pacman"),
            PackageManager::Apt => env.tools.has("apt-get"),
            _ => false,
        }
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let names = match env.distro.pm {
            PackageManager::Pacman => pacman_orphans(env, cancel),
            PackageManager::Apt => env
                .runner
                .run(&CmdSpec::user(["apt-get", "-s", "autoremove"]), cancel)
                .map(|o| parse_apt_autoremove(&o.stdout))
                .unwrap_or_default(),
            _ => return vec![],
        };
        if names.is_empty() {
            return vec![];
        }
        let preview = names.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
        let more = if names.len() > 8 { format!(" and {} more", names.len() - 8) } else { String::new() };
        let title = format!("{} unused package{}", names.len(), if names.len() == 1 { "" } else { "s" });
        if env.distro.pm == PackageManager::Apt {
            return RootSug {
                id: "orphans",
                title,
                detail: format!("Installed only as dependencies that nothing needs now: {preview}{more}."),
                items: vec![item(APT_LABEL, 0)],
                runnable: ready(env, RootAction::AptAutoremove).is_some(),
                fallback: sudo("apt-get", &["autoremove"]),
                choice: false,
            }
            .build();
        }
        let mut sizes = vec![];
        if let Ok(out) = env
            .runner
            .run(&CmdSpec::user(["pacman".to_string(), "-Qi".into()].into_iter().chain(names.clone())), cancel)
        {
            sizes = parse_pacman_sizes(&out.stdout);
        }
        let items = names.iter().map(|n| item(n, sizes.iter().find(|(s, _)| s == n).map_or(0, |(_, b)| *b))).collect();
        let mut fallback = sudo("pacman", &["-Rn"]);
        fallback.extend(names.iter().take(100).cloned());
        let probe = RootAction::RemoveOrphans { pkgs: names.clone() };
        RootSug {
            id: "orphans",
            title,
            detail: format!(
                "Installed only as dependencies that nothing needs now: {preview}{more}. Tick the ones to remove. Only these packages go; pacman refuses any that something still needs."
            ),
            items,
            runnable: ready(env, probe).is_some(),
            fallback,
            choice: false,
        }
        .build()
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        match env.distro.pm {
            PackageManager::Apt => option_plan(selection, env, &[(APT_LABEL, RootAction::AptAutoremove)]),
            PackageManager::Pacman => {
                // Only names that are still orphans right now.
                let current = pacman_orphans(env, &AtomicBool::new(false));
                let pkgs: Vec<String> =
                    current.into_iter().filter(|n| selection.iter().any(|i| i.selected && &i.label == n)).collect();
                if pkgs.is_empty() {
                    return Plan::default();
                }
                ready(env, RootAction::RemoveOrphans { pkgs })
                    .map(|s| Plan { actions: vec![Action::Exec(s)] })
                    .unwrap_or_default()
            }
            _ => Plan::default(),
        }
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        run_commands(plan, env, cancel, progress)
    }
}

// ---- old snap revisions --------------------------------------------------------

pub struct SnapRevisions;

/// `snap list --all`: (name, revision) of every disabled revision.
pub fn parse_snap_disabled(text: &str) -> Vec<(String, String)> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let cols: Vec<&str> = l.split_whitespace().collect();
            let disabled = cols.last()?.split(',').any(|n| n == "disabled");
            (disabled && cols.len() >= 4).then(|| (cols[0].to_string(), cols[2].to_string()))
        })
        .filter(|(n, r)| privileged::is_snap_name(n) && !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
        .collect()
}

fn snap_label(name: &str, rev: &str) -> String {
    format!("{name} revision {rev}")
}

fn snap_disabled(env: &Env, cancel: &AtomicBool) -> Vec<(String, String)> {
    let Some(snap) = env.tools.path("snap") else { return vec![] };
    let argv = [snap.to_string_lossy().into_owned(), "list".into(), "--all".into()];
    env.runner.run(&CmdSpec::user(argv), cancel).map(|o| parse_snap_disabled(&o.stdout)).unwrap_or_default()
}

impl CleanupProvider for SnapRevisions {
    fn id(&self) -> &'static str {
        "snap-revisions"
    }

    fn available(&self, env: &Env) -> bool {
        env.tools.has("snap")
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let revs = snap_disabled(env, cancel);
        let Some((n0, r0)) = revs.first().cloned() else { return vec![] };
        let snaps = env.sys.join("var/lib/snapd/snaps");
        let items = revs
            .iter()
            .map(|(n, r)| {
                let bytes = fs::metadata(snaps.join(format!("{n}_{r}.snap"))).map_or(0, |m| m.len());
                item(&snap_label(n, r), bytes)
            })
            .collect();
        RootSug {
            id: "snap-revisions",
            title: "Old snap revisions".into(),
            detail: "Earlier versions snap keeps for rolling back. The version in use is not touched.".into(),
            items,
            runnable: ready(env, RootAction::SnapRemove { name: n0.clone(), rev: r0.clone() }).is_some(),
            fallback: sudo_action(&RootAction::SnapRemove { name: n0, rev: r0 }),
            choice: false,
        }
        .build()
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        let actions = snap_disabled(env, &AtomicBool::new(false))
            .into_iter()
            .filter(|(n, r)| selection.iter().any(|i| i.selected && i.label == snap_label(n, r)))
            .filter_map(|(name, rev)| ready(env, RootAction::SnapRemove { name, rev }))
            .map(Action::Exec)
            .collect();
        Plan { actions }
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        run_commands(plan, env, cancel, progress)
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_dir;
    use super::*;
    use crate::core::diskmgr::{
        ToolSet,
        distro::parse_os_release,
        exec::{CmdOutput, FakeRunner},
    };
    use std::os::unix::fs::PermissionsExt;

    fn tools(home: &std::path::Path, progs: &[&str]) -> ToolSet {
        let d = home.join("bin");
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        for p in progs {
            fs::write(d.join(p), "#!/bin/sh\n").unwrap();
            fs::set_permissions(d.join(p), fs::Permissions::from_mode(0o755)).unwrap();
        }
        ToolSet::detect_in(&[d], crate::core::diskmgr::tools::KNOWN)
    }

    fn env<'a>(home: &std::path::Path, os: &str, progs: &[&str], r: &'a FakeRunner) -> Env<'a> {
        let mut e = Env::rooted(home.to_path_buf(), r);
        e.distro = parse_os_release(os);
        e.tools = tools(home, progs);
        e
    }

    fn fill(dir: PathBuf, len: usize) {
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("blob"), vec![0u8; len]).unwrap();
    }

    #[test]
    fn parsers() {
        assert_eq!(parse_pacman_orphans("libfoo\nlibbar\n\n"), vec!["libfoo", "libbar"]);
        assert!(parse_pacman_orphans("error: no targets\n").is_empty());
        let apt = "Reading package lists...\nRemv libold1 [1.0-1]\nRemv libold2 [2.0] [x]\nInst a [1]\n";
        assert_eq!(parse_apt_autoremove(apt), vec!["libold1", "libold2"]);
    }

    /// Answers `pacman -Q` with `installed`.
    fn pacman_q(installed: &'static str) -> FakeRunner {
        FakeRunner {
            calls: Default::default(),
            reply: Box::new(move |_| Ok(CmdOutput { code: Some(0), stdout: installed.into(), stderr: String::new() })),
        }
    }

    /// A pacman cache with the installed foo, an old foo and a removed bar.
    fn pacman_cache(e: &Env) {
        let dir = e.sys.join("var/cache/pacman/pkg");
        fs::create_dir_all(dir.join("download-x1")).unwrap();
        fs::write(dir.join("foo-1:1.0-1-x86_64.pkg.tar.zst"), vec![0u8; 1000]).unwrap();
        fs::write(dir.join("foo-1:1.0-1-x86_64.pkg.tar.zst.sig"), vec![0u8; 10]).unwrap();
        fs::write(dir.join("foo-1:0.9-1-x86_64.pkg.tar.zst"), vec![0u8; 3000]).unwrap();
        fs::write(dir.join("foo-1:0.9-1-x86_64.pkg.tar.zst.sig"), vec![0u8; 10]).unwrap();
        fs::write(dir.join("bar-2.0-3-any.pkg.tar.xz"), vec![0u8; 2000]).unwrap();
        fs::write(dir.join("notes.txt"), vec![0u8; 99999]).unwrap();
    }

    #[test]
    fn pacman_keys_and_installed_parsing() {
        assert_eq!(pacman_pkg_key("foo-bar-1.2-3-x86_64.pkg.tar.zst"), Some("foo-bar-1.2-3"));
        assert_eq!(pacman_pkg_key("foo-1:1.2-3-any.pkg.tar.zst.sig"), Some("foo-1:1.2-3"));
        assert_eq!(pacman_pkg_key("download-abc"), None);
        let set = parse_pacman_installed("foo 1:1.0-1\nbar-baz 2.0-1\nbroken\n");
        assert!(set.contains("foo-1:1.0-1") && set.contains("bar-baz-2.0-1"));
        assert_eq!(set.len(), 2);
    }

    #[test]
    fn pacman_cache_counts_only_what_pacman_sc_removes() {
        let home = test_dir("root-pkg");
        let r = pacman_q("foo 1:1.0-1\n");
        let e = env(&home, "ID=arch", &["pacman", "pkexec"], &r);
        pacman_cache(&e);
        let p = PkgCache { min_bytes: 1000 };
        let s = &p.scan(&e, &AtomicBool::new(false))[0];
        assert_eq!(s.est_bytes, Some(3010 + 2000), "old foo with its signature, and bar");
        assert_eq!((s.scope, s.risk), (Scope::Root, Risk::Review));
        assert!(s.items.iter().all(|i| !i.selected), "root work is never pre-selected");

        assert!(p.plan(&s.items, &e).actions.is_empty(), "unselected means no plan");
        let mut items = s.items.clone();
        items[0].selected = true;
        let plan = p.plan(&items, &e);
        let Action::Exec(spec) = &plan.actions[0] else { panic!("expected a command") };
        assert!(spec.privileged);
        assert!(spec.argv[0].ends_with("/pacman"));
        assert_eq!(&spec.argv[1..], ["-Sc", "--noconfirm"]);
        assert!(r.calls().iter().all(|c| !c.privileged), "planning runs nothing as root");
    }

    #[test]
    fn pacman_cache_is_not_offered_when_pacman_cannot_list_packages() {
        let home = test_dir("root-pkg-noq");
        let r = FakeRunner {
            calls: Default::default(),
            reply: Box::new(|_| Ok(CmdOutput { code: Some(1), ..Default::default() })),
        };
        let e = env(&home, "ID=arch", &["pacman", "pkexec"], &r);
        pacman_cache(&e);
        assert!(PkgCache { min_bytes: 1 }.scan(&e, &AtomicBool::new(false)).is_empty());
    }

    #[test]
    fn plan_ignores_what_the_selection_claims() {
        let home = test_dir("root-forge");
        let r = FakeRunner::ok();
        let e = env(&home, "ID=debian", &["apt-get", "pkexec"], &r);
        let forged = vec![Item { label: "rm -rf /".into(), path: Some("/".into()), bytes: 0, selected: true }];
        let plan = PkgCache::default().plan(&forged, &e);
        assert_eq!(plan.actions.len(), 1);
        let Action::Exec(spec) = &plan.actions[0] else { panic!() };
        assert_eq!(&spec.argv[1..], ["clean"], "the command comes from RootAction, not the item");
    }

    #[test]
    fn without_pkexec_or_the_tool_only_a_command_is_offered() {
        let home = test_dir("root-hint");
        let r = pacman_q("foo 1:1.0-1\n");
        let e = env(&home, "ID=arch", &["pkexec"], &r); // pacman not in a trusted folder
        pacman_cache(&e);
        let s = &PkgCache { min_bytes: 1000 }.scan(&e, &AtomicBool::new(false))[0];
        assert_eq!((s.scope, s.risk), (Scope::User, Risk::SuggestOnly));
        assert_eq!(s.hint.as_deref(), Some(&["sudo", "pacman", "-Sc", "--noconfirm"].map(String::from)[..]));
        assert!(s.items.is_empty());
        assert!(PkgCache::default().plan(&[], &e).actions.is_empty());

        let e = env(&home, "ID=arch", &["pacman"], &r); // no pkexec
        let s = &PkgCache { min_bytes: 1000 }.scan(&e, &AtomicBool::new(false))[0];
        assert_eq!(s.risk, Risk::SuggestOnly);
    }

    #[test]
    fn small_caches_and_unknown_distros_are_ignored() {
        let home = test_dir("root-small");
        let r = FakeRunner::ok();
        let e = env(&home, "ID=debian", &["apt-get", "pkexec"], &r);
        fill(e.sys.join("var/cache/apt/archives"), 10);
        assert!(PkgCache::default().scan(&e, &AtomicBool::new(false)).is_empty());
        let e = env(&home, "ID=templeos", &["pkexec"], &r);
        assert!(!PkgCache::default().available(&e));
        assert!(PkgCache::default().scan(&e, &AtomicBool::new(false)).is_empty());
    }

    #[test]
    fn journal_offers_only_the_excess() {
        let home = test_dir("root-journal");
        let r = FakeRunner::ok();
        let e = env(&home, "ID=arch", &["journalctl", "pkexec"], &r);
        let dir = e.sys.join("var/log/journal");
        fill(dir.clone(), 1 << 20);
        assert!(Journal.scan(&e, &AtomicBool::new(false)).is_empty(), "under the limit");
        let f = fs::File::create(dir.join("big")).unwrap();
        f.set_len(600 << 20).unwrap();
        let s = &Journal.scan(&e, &AtomicBool::new(false))[0];
        assert_eq!(s.scope, Scope::Root);
        assert_eq!(s.est_bytes, Some((600 << 20) + (1 << 20) - (100 << 20)));
        assert!(s.choice);
        assert_eq!(s.items.len(), 1, "nothing is older than a week yet");
        let mut items = s.items.clone();
        items[0].selected = true;
        let Action::Exec(spec) = &Journal.plan(&items, &e).actions[0] else { panic!() };
        assert_eq!(spec.argv[1], "--vacuum-size=100M");

        // Archived files from a month ago make the time-based option appear.
        let machine = dir.join("abc123");
        fs::create_dir_all(&machine).unwrap();
        let old = machine.join("system@x.journal");
        fs::write(&old, vec![0u8; 4096]).unwrap();
        let t = SystemTime::now() - Duration::from_secs(30 * 86400);
        fs::File::open(&old).unwrap().set_times(fs::FileTimes::new().set_modified(t)).unwrap();
        let s = &Journal.scan(&e, &AtomicBool::new(false))[0];
        let time = s.items.iter().find(|i| i.label == J_TIME).unwrap();
        assert_eq!(time.bytes, 4096);
        let mut items = s.items.clone();
        items.iter_mut().for_each(|i| i.selected = i.label == J_TIME);
        let Action::Exec(spec) = &Journal.plan(&items, &e).actions[0] else { panic!() };
        assert_eq!(spec.argv[1], "--vacuum-time=7d");
    }

    #[test]
    fn coredumps_count_only_old_regular_files() {
        let home = test_dir("root-core");
        let r = FakeRunner::ok();
        let e = env(&home, "ID=arch", &["find", "pkexec"], &r);
        let dir = coredump_dir(&e);
        fill(dir.clone(), 100); // fresh
        let old = dir.join("old.zst");
        fs::write(&old, vec![0u8; 700]).unwrap();
        let t = SystemTime::now() - Duration::from_secs(30 * 86400);
        fs::File::open(&old).unwrap().set_times(fs::FileTimes::new().set_modified(t)).unwrap();
        let s = &Coredumps.scan(&e, &AtomicBool::new(false))[0];
        let got: Vec<_> = s.items.iter().map(|i| (i.label.as_str(), i.bytes)).collect();
        assert_eq!(got, vec![(CORE_OLD, 700), (CORE_ALL, 800)]);
        assert_eq!(s.est_bytes, Some(800), "alternatives: the largest one");
        assert_eq!(s.scope, Scope::Root);
        let mut items = s.items.clone();
        items[1].selected = true;
        let Action::Exec(spec) = &Coredumps.plan(&items, &e).actions[0] else { panic!() };
        assert_eq!(&spec.argv[1..], ["/var/lib/systemd/coredump", "-xdev", "-type", "f", "-delete"]);
    }

    #[test]
    fn orphans_are_advice_only_and_never_planned() {
        let home = test_dir("root-orphans");
        let r = FakeRunner {
            calls: Default::default(),
            reply: Box::new(|c| {
                assert!(!c.privileged);
                Ok(CmdOutput { code: Some(0), stdout: "libfoo\nlibbar\n".into(), stderr: String::new() })
            }),
        };
        let e = env(&home, "ID=arch", &["pacman"], &r);
        let s = &Orphans.scan(&e, &AtomicBool::new(false))[0];
        assert_eq!((s.risk, s.scope), (Risk::SuggestOnly, Scope::User));
        assert_eq!(s.hint.as_deref(), Some(&["sudo", "pacman", "-Rn", "libfoo", "libbar"].map(String::from)[..]));
        assert!(Orphans.plan(&[], &e).actions.is_empty());
        let forged = Plan { actions: vec![Action::RemovePath("/etc".into())] };
        let out = Orphans.run(&forged, &e, &AtomicBool::new(false), &|_| {});
        assert_eq!(out.freed, 0, "deletes are refused");
        assert!(std::path::Path::new("/etc").exists());
    }

    #[test]
    fn orphans_with_pkexec_are_removable_one_by_one() {
        let home = test_dir("root-orphans-run");
        let r = FakeRunner {
            calls: Default::default(),
            reply: Box::new(|c| {
                assert!(!c.privileged, "scanning and planning run nothing as root");
                let out = if c.argv.get(1).map(String::as_str) == Some("-Qi") {
                    "Name            : libfoo\nInstalled Size  : 2.00 MiB\n\nName            : libbar\nInstalled Size  : 512.00 KiB\n"
                } else {
                    "libfoo\nlibbar\n"
                };
                Ok(CmdOutput { code: Some(0), stdout: out.into(), stderr: String::new() })
            }),
        };
        let e = env(&home, "ID=arch", &["pacman", "pkexec"], &r);
        let s = &Orphans.scan(&e, &AtomicBool::new(false))[0];
        assert_eq!((s.risk, s.scope), (Risk::Review, Scope::Root));
        let got: Vec<_> = s.items.iter().map(|i| (i.label.as_str(), i.bytes, i.selected)).collect();
        assert_eq!(got, vec![("libfoo", 2 << 20, false), ("libbar", 512 << 10, false)]);
        let mut items = s.items.clone();
        items[1].selected = true;
        items.push(Item { label: "linux".into(), path: None, bytes: 0, selected: true });
        let plan = Orphans.plan(&items, &e);
        let Action::Exec(spec) = &plan.actions[0] else { panic!() };
        assert!(spec.privileged);
        assert_eq!(&spec.argv[1..], ["-Rn", "--noconfirm", "libbar"], "only current orphans the user ticked");
        assert!(Orphans.plan(&s.items, &e).actions.is_empty(), "nothing ticked");
    }

    #[test]
    fn size_and_paccache_parsing() {
        assert_eq!(parse_size("456.62 MiB"), Some((456.62 * 1048576.0) as u64));
        assert_eq!(parse_size("1.5 GiB"), Some(1610612736));
        assert_eq!(parse_size("12 B"), Some(12));
        assert_eq!(parse_size("3,5 KiB"), Some(3584));
        assert_eq!(parse_size("lots"), None);
        assert_eq!(parse_size("1 parsec"), None);
        let dry = "==> finished dry run: 17 candidates (disk space saved: 456.62 MiB)\n";
        assert_eq!(parse_paccache_saved(dry), Some((456.62 * 1048576.0) as u64));
        assert_eq!(parse_paccache_saved("==> no candidate packages found for pruning"), Some(0));
        assert_eq!(parse_paccache_saved("error: something"), None);
    }

    #[test]
    fn pacman_cache_offers_three_alternatives_with_paccache() {
        let home = test_dir("root-paccache");
        let r = FakeRunner {
            calls: Default::default(),
            reply: Box::new(|c| {
                let out = if c.argv[0].ends_with("paccache") {
                    assert_eq!(&c.argv[1..], ["-d", "-k2"], "a dry run only");
                    "==> finished dry run: 1 candidates (disk space saved: 3000 B)"
                } else {
                    "foo 1:1.0-1\n"
                };
                Ok(CmdOutput { code: Some(0), stdout: out.into(), stderr: String::new() })
            }),
        };
        let e = env(&home, "ID=arch", &["pacman", "paccache", "pkexec"], &r);
        pacman_cache(&e);
        let s = &PkgCache { min_bytes: 1000 }.scan(&e, &AtomicBool::new(false))[0];
        let got: Vec<_> = s.items.iter().map(|i| (i.label.as_str(), i.bytes)).collect();
        assert_eq!(got, vec![(PAC_SC, 5010), (PAC_KEEP2, 3000), (PAC_ALL, 6020)]);
        assert!(s.choice);
        assert_eq!(s.est_bytes, Some(6020));
        for (label, want) in [(PAC_KEEP2, vec!["-r", "-k2"]), (PAC_ALL, vec!["-r", "-k0"])] {
            let mut items = s.items.clone();
            items.iter_mut().for_each(|i| i.selected = i.label == label);
            let plan = PkgCache::default().plan(&items, &e);
            let Action::Exec(spec) = &plan.actions[0] else { panic!() };
            assert!(spec.privileged && spec.argv[0].ends_with("/paccache"));
            assert_eq!(spec.argv[1..], want);
        }
        assert!(r.calls().iter().all(|c| !c.privileged));
    }

    #[test]
    fn pacman_download_leftovers() {
        let home = test_dir("root-dl");
        let r = FakeRunner::ok();
        let e = env(&home, "ID=arch", &["find", "pkexec"], &r);
        let cache = e.sys.join("var/cache/pacman/pkg");
        fs::create_dir_all(&cache).unwrap();
        assert!(PacmanDownloads.scan(&e, &AtomicBool::new(false)).is_empty(), "none left");
        fs::write(cache.join("download-file.pkg.tar.zst"), "not a folder").unwrap();
        assert!(PacmanDownloads.scan(&e, &AtomicBool::new(false)).is_empty(), "only folders count");
        fs::create_dir_all(cache.join("download-abc")).unwrap();
        fs::write(cache.join("download-abc/part"), vec![0u8; 300]).unwrap();
        let s = &PacmanDownloads.scan(&e, &AtomicBool::new(false))[0];
        assert_eq!((s.scope, s.est_bytes), (Scope::Root, Some(300)));
        let mut items = s.items.clone();
        items[0].selected = true;
        let Action::Exec(spec) = &PacmanDownloads.plan(&items, &e).actions[0] else { panic!() };
        assert_eq!(RootAction::from_spec(spec, &e.tools), Some(RootAction::PacmanDownloadDirs));

        // While pacman runs, its downloads are in use.
        fs::create_dir_all(e.sys.join("var/lib/pacman")).unwrap();
        fs::write(e.sys.join("var/lib/pacman/db.lck"), "").unwrap();
        assert!(PacmanDownloads.scan(&e, &AtomicBool::new(false)).is_empty());
        assert!(PacmanDownloads.plan(&items, &e).actions.is_empty());
    }

    #[test]
    fn snap_disabled_revisions() {
        let list = "Name    Version   Rev    Tracking       Publisher   Notes\n\
                    core20  20240111  2182   latest/stable  canonical✓  base\n\
                    core20  20231123  2105   latest/stable  canonical✓  base,disabled\n\
                    firefox 120.0     3504   latest/stable  mozilla✓    disabled\n\
                    Evil;x  1         1      -              x           disabled\n";
        assert_eq!(
            parse_snap_disabled(list),
            vec![("core20".to_string(), "2105".to_string()), ("firefox".to_string(), "3504".to_string())]
        );
        let home = test_dir("root-snap");
        let r = FakeRunner {
            calls: Default::default(),
            reply: Box::new(move |_| Ok(CmdOutput { code: Some(0), stdout: list.into(), stderr: String::new() })),
        };
        let e = env(&home, "ID=ubuntu", &["snap", "pkexec"], &r);
        fs::create_dir_all(e.sys.join("var/lib/snapd/snaps")).unwrap();
        fs::write(e.sys.join("var/lib/snapd/snaps/core20_2105.snap"), vec![0u8; 900]).unwrap();
        let s = &SnapRevisions.scan(&e, &AtomicBool::new(false))[0];
        assert_eq!(s.items[0].bytes, 900);
        assert_eq!(s.scope, Scope::Root);
        let mut items = s.items.clone();
        items[0].selected = true;
        let plan = SnapRevisions.plan(&items, &e);
        assert_eq!(plan.actions.len(), 1);
        let Action::Exec(spec) = &plan.actions[0] else { panic!() };
        assert_eq!(&spec.argv[1..], ["remove", "core20", "--revision=2105"]);
    }

    #[test]
    fn no_orphans_means_no_suggestion() {
        let home = test_dir("root-noorphans");
        let r = FakeRunner {
            calls: Default::default(),
            reply: Box::new(|_| Ok(CmdOutput { code: Some(1), ..Default::default() })),
        };
        let e = env(&home, "ID=arch", &["pacman"], &r);
        assert!(Orphans.scan(&e, &AtomicBool::new(false)).is_empty());
    }

    #[test]
    fn root_run_refuses_file_deletes() {
        let home = test_dir("root-nodelete");
        fs::write(home.join("keep"), "x").unwrap();
        let r = FakeRunner::ok();
        let e = env(&home, "ID=arch", &["pacman", "pkexec"], &r);
        let plan = Plan { actions: vec![Action::RemovePath(home.join("keep"))] };
        let out = PkgCache::default().run(&plan, &e, &AtomicBool::new(false), &|_| {});
        assert_eq!(out.errors.len(), 1);
        assert!(home.join("keep").exists());
    }
}
