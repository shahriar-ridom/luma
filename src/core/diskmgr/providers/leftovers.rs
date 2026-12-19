//! Things people leave lying around: installers in Downloads, config
//! backups, Python virtual environments and Electron app caches. Files that
//! may be the user's own data go to the Trash, so they can be brought back.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime},
};

use crate::core::{
    diskmgr::{Action, CleanupProvider, Env, Item, Outcome, Plan, Risk, Scope, Suggestion, safety::PathPolicy},
    metadata::dir_stats,
};

fn days_since(t: Option<SystemTime>) -> Option<u64> {
    SystemTime::now().duration_since(t?).ok().map(|d| d.as_secs() / 86400)
}

fn age_text(days: Option<u64>) -> String {
    match days {
        Some(0) | None => "changed today".into(),
        Some(1) => "changed yesterday".into(),
        Some(d) => format!("changed {d} days ago"),
    }
}

/// Size of a file or folder, never following links.
fn size_of(p: &Path, cancel: &AtomicBool) -> u64 {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => dir_stats(p, cancel).bytes,
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

fn suggestion(id: &str, title: &str, detail: String, risk: Risk, items: Vec<Item>) -> Vec<Suggestion> {
    if items.is_empty() {
        return vec![];
    }
    vec![Suggestion {
        id: id.into(),
        title: title.into(),
        detail,
        est_bytes: Some(items.iter().map(|i| i.bytes).sum()),
        risk,
        scope: Scope::User,
        items,
        hint: None,
        choice: false,
    }]
}

/// Picked paths that the provider would still offer right now: the plan only
/// uses paths that pass `still_ok`, whatever the selection says.
fn picked<'a>(selection: &'a [Item], still_ok: impl Fn(&Path) -> bool + 'a) -> impl Iterator<Item = PathBuf> + 'a {
    selection.iter().filter(|i| i.selected).filter_map(|i| i.path.clone()).filter(move |p| still_ok(p))
}

// ---- Downloads ---------------------------------------------------------------------

/// The XDG download folder from `user-dirs.dirs`, or `~/Downloads`.
pub fn downloads_dir(env: &Env) -> PathBuf {
    let conf = env.home.join(".config/user-dirs.dirs");
    fs::read_to_string(conf)
        .ok()
        .and_then(|t| {
            t.lines().find_map(|l| {
                let v = l.trim().strip_prefix("XDG_DOWNLOAD_DIR=")?.trim_matches('"');
                let p = match v.strip_prefix("$HOME") {
                    Some(rest) => env.home.join(rest.trim_start_matches('/')),
                    None => PathBuf::from(v),
                };
                (p.is_absolute() && p != env.home).then_some(p)
            })
        })
        .unwrap_or_else(|| env.home.join("Downloads"))
}

/// Installers, archives and disk images.
pub fn is_installer(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    const ENDS: &[&str] = &[
        ".appimage",
        ".zip",
        ".7z",
        ".rar",
        ".tgz",
        ".txz",
        ".iso",
        ".img",
        ".exe",
        ".msi",
        ".deb",
        ".rpm",
        ".dmg",
        ".flatpakref",
        ".run",
    ];
    ENDS.iter().any(|e| n.ends_with(e)) || n.contains(".tar.") || n.ends_with(".tar")
}

pub struct DownloadLeftovers {
    pub min_days: u64,
}

impl Default for DownloadLeftovers {
    fn default() -> Self {
        Self { min_days: 14 }
    }
}

impl DownloadLeftovers {
    fn candidates(&self, env: &Env) -> Vec<(PathBuf, fs::Metadata)> {
        let mut v: Vec<_> = fs::read_dir(downloads_dir(env))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| is_installer(&e.file_name().to_string_lossy()))
            .filter_map(|e| Some((e.path(), fs::symlink_metadata(e.path()).ok()?)))
            .filter(|(_, m)| m.is_file() && days_since(m.modified().ok()).is_some_and(|d| d >= self.min_days))
            .collect();
        v.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
        v
    }
}

impl CleanupProvider for DownloadLeftovers {
    fn id(&self) -> &'static str {
        "downloads"
    }

    fn available(&self, env: &Env) -> bool {
        downloads_dir(env).is_dir()
    }

    fn scan(&self, env: &Env, _cancel: &AtomicBool) -> Vec<Suggestion> {
        let dir = downloads_dir(env);
        let items = self
            .candidates(env)
            .into_iter()
            .map(|(p, m)| Item {
                label: format!(
                    "{} · {}",
                    p.strip_prefix(&dir).unwrap_or(&p).display(),
                    age_text(days_since(m.modified().ok()))
                ),
                path: Some(p),
                bytes: m.len(),
                selected: false,
            })
            .collect();
        suggestion(
            "downloads",
            "Old installers and archives in Downloads",
            format!(
                "AppImages, archives, disk images and installers not changed for {} days. They go to the Trash.",
                self.min_days
            ),
            Risk::Review,
            items,
        )
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        let ok: Vec<PathBuf> = self.candidates(env).into_iter().map(|(p, _)| p).collect();
        Plan { actions: picked(selection, |p| ok.iter().any(|o| o == p)).map(Action::TrashPath).collect() }
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        let policy = PathPolicy::new(vec![downloads_dir(env)], Duration::ZERO);
        super::execute(plan, env, cancel, progress, &policy, false)
    }
}

// ---- config backups -------------------------------------------------------------------

pub struct ConfigBackups;

/// Backups changed more recently than this are still in use.
const BACKUP_MIN_DAYS: u64 = 7;

/// A backup copy by its name: `foo.bak`, `foo.bak-2024…`, `foo~`,
/// `.config-backup-…`, `foo.backup`, `hypr.bak-20261109-204500`.
pub fn is_backup_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".bak")
        || n.ends_with(".backup")
        || n.ends_with(".orig")
        || n.contains(".bak-")
        || n.contains(".bak.")
        || n.starts_with(".config-backup")
        || n.starts_with("config-backup")
        || (n.ends_with('~') && n.len() > 1)
}

impl ConfigBackups {
    fn roots(env: &Env) -> Vec<PathBuf> {
        vec![env.home.clone(), env.home.join(".config"), env.home.join(".local/share")]
    }

    fn candidates(env: &Env) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = Self::roots(env)
            .iter()
            .flat_map(|r| fs::read_dir(r).into_iter().flatten().flatten())
            .filter(|e| is_backup_name(&e.file_name().to_string_lossy()))
            .map(|e| e.path())
            .collect();
        // A folder called "backup" straight in the home folder.
        for name in ["backup", "backups", ".backup"] {
            let p = env.home.join(name);
            if fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
                v.push(p);
            }
        }
        // Apps that keep a rolling backup of their own settings rewrite it
        // all the time; only copies left alone for a while are offered.
        v.retain(|p| {
            let m = fs::symlink_metadata(p).ok().and_then(|m| m.modified().ok());
            days_since(m).is_some_and(|d| d >= BACKUP_MIN_DAYS)
        });
        v.sort();
        v
    }
}

impl CleanupProvider for ConfigBackups {
    fn id(&self) -> &'static str {
        "config-backups"
    }

    fn available(&self, env: &Env) -> bool {
        env.home.is_dir()
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let items = Self::candidates(env)
            .into_iter()
            .map(|p| {
                let link = fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink());
                let mut label = format!("~/{}", p.strip_prefix(&env.home).unwrap_or(&p).display());
                if link {
                    label.push_str(" (link only; what it points to stays)");
                }
                let modified = fs::symlink_metadata(&p).ok().and_then(|m| m.modified().ok());
                label.push_str(&format!(" · {}", age_text(days_since(modified))));
                Item { label, bytes: size_of(&p, cancel), path: Some(p), selected: false }
            })
            .collect();
        suggestion(
            "config-backups",
            "Old configuration backups",
            "Copies such as *.bak, ~/.config-backup-* and ~/backup. Check that you no longer need them; they go to the Trash."
                .into(),
            Risk::Review,
            items,
        )
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        let ok = Self::candidates(env);
        Plan { actions: picked(selection, |p| ok.iter().any(|o| o == p)).map(Action::TrashPath).collect() }
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        let policy = PathPolicy::new(Self::roots(env), Duration::ZERO);
        super::execute(plan, env, cancel, progress, &policy, false)
    }
}

// ---- Python virtual environments --------------------------------------------------------

pub struct PythonVenvs;

impl PythonVenvs {
    /// Folders that hold stand-alone environments, one per child.
    fn roots(env: &Env) -> Vec<PathBuf> {
        vec![env.data_dir.clone(), env.home.join(".virtualenvs"), env.data_dir.join("virtualenvs")]
    }

    fn is_venv(p: &Path) -> bool {
        fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()) && p.join("pyvenv.cfg").is_file()
    }

    fn candidates(env: &Env) -> Vec<PathBuf> {
        let data = env.data_dir.clone();
        let mut v: Vec<PathBuf> = Self::roots(env)
            .iter()
            .flat_map(|r| {
                let in_data = *r == data;
                fs::read_dir(r).into_iter().flatten().flatten().filter_map(move |e| {
                    let n = e.file_name().to_string_lossy().to_ascii_lowercase();
                    // In the data folder only names that say they are one.
                    (!in_data || n.ends_with("venv") || n.ends_with("-env")).then(|| e.path())
                })
            })
            .filter(|p| Self::is_venv(p))
            .collect();
        v.sort();
        v.dedup();
        v
    }
}

impl CleanupProvider for PythonVenvs {
    fn id(&self) -> &'static str {
        "venvs"
    }

    fn available(&self, env: &Env) -> bool {
        Self::roots(env).iter().any(|r| r.is_dir())
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let items = Self::candidates(env)
            .into_iter()
            .map(|p| {
                // pyvenv.cfg changes when the environment is recreated; bin/ when
                // packages are installed.
                let used = [p.join("pyvenv.cfg"), p.join("bin"), p.join("lib")]
                    .iter()
                    .filter_map(|f| fs::metadata(f).ok()?.modified().ok())
                    .max();
                let label =
                    format!("~/{} · {}", p.strip_prefix(&env.home).unwrap_or(&p).display(), age_text(days_since(used)));
                Item { label, bytes: dir_stats(&p, cancel).bytes, path: Some(p), selected: false }
            })
            .collect();
        suggestion(
            "venvs",
            "Python virtual environments",
            "Stand-alone environments that apps or tools created. The tool that uses one recreates it, or stops working until reinstalled, so only remove ones you recognise."
                .into(),
            Risk::Review,
            items,
        )
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        let ok = Self::candidates(env);
        Plan { actions: picked(selection, |p| ok.iter().any(|o| o == p)).map(Action::RemovePath).collect() }
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        let policy = PathPolicy::new(Self::roots(env), Duration::ZERO);
        super::execute(plan, env, cancel, progress, &policy, false)
    }
}

// ---- Electron and Chromium app caches -----------------------------------------------------

pub struct AppCaches;

/// Cache folders Chromium-based apps keep in their config folder.
const APP_CACHE_DIRS: &[&str] = &[
    "Cache",
    "Code Cache",
    "GPUCache",
    "DawnCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "GrShaderCache",
    "ShaderCache",
    "Service Worker/CacheStorage",
    "Service Worker/ScriptCache",
];

const APP_MIN_BYTES: u64 = 1 << 20;

impl AppCaches {
    /// Cache folders of one app, as real folders (never through links).
    fn dirs_of(app: &Path) -> Vec<PathBuf> {
        if !fs::symlink_metadata(app).is_ok_and(|m| m.is_dir()) {
            return vec![];
        }
        APP_CACHE_DIRS
            .iter()
            .map(|d| app.join(d))
            .filter(|d| {
                // Every step must be a real folder: `Service Worker` too.
                let mut cur = app.to_path_buf();
                d.strip_prefix(app).is_ok_and(|rel| {
                    rel.components().all(|c| {
                        cur.push(c);
                        fs::symlink_metadata(&cur).is_ok_and(|m| m.is_dir())
                    })
                })
            })
            .collect()
    }

    fn apps(env: &Env) -> Vec<(String, Vec<PathBuf>)> {
        let mut v: Vec<(String, Vec<PathBuf>)> = fs::read_dir(env.home.join(".config"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| (e.file_name().to_string_lossy().into_owned(), Self::dirs_of(&e.path())))
            .filter(|(_, d)| !d.is_empty())
            .collect();
        v.sort();
        v
    }
}

impl CleanupProvider for AppCaches {
    fn id(&self) -> &'static str {
        "app-caches"
    }

    fn available(&self, env: &Env) -> bool {
        env.home.join(".config").is_dir()
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let mut items = vec![];
        for (name, dirs) in Self::apps(env) {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let bytes: u64 = dirs.iter().map(|d| dir_stats(d, cancel).bytes).sum();
            if bytes >= APP_MIN_BYTES {
                items.push(Item { label: name, path: None, bytes, selected: true });
            }
        }
        items.sort_by_key(|i| std::cmp::Reverse(i.bytes));
        suggestion(
            "app-caches",
            "App caches (Electron and Chromium apps)",
            "Cache, Code Cache, GPUCache and similar folders in ~/.config. Apps rebuild them; close an app first for the best result."
                .into(),
            Risk::Safe,
            items,
        )
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        let actions = Self::apps(env)
            .into_iter()
            .filter(|(name, _)| selection.iter().any(|i| i.selected && &i.label == name))
            .flat_map(|(_, dirs)| dirs)
            .flat_map(|d| {
                let mut kids: Vec<PathBuf> =
                    fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()).collect();
                kids.sort();
                kids
            })
            .map(Action::RemovePath)
            .collect();
        Plan { actions }
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        let roots = Self::apps(env).into_iter().flat_map(|(_, d)| d).collect();
        super::execute(plan, env, cancel, progress, &PathPolicy::new(roots, Duration::ZERO), false)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{test_dir, test_file};
    use super::*;
    use crate::core::diskmgr::exec::FakeRunner;
    use std::os::unix::fs::symlink;

    fn age_paths(paths: &[PathBuf], days: u64) {
        let t = SystemTime::now() - Duration::from_secs(days * 86400);
        for p in paths {
            fs::File::open(p).unwrap().set_times(fs::FileTimes::new().set_modified(t)).unwrap();
        }
    }

    fn select_all(items: &[Item]) -> Vec<Item> {
        items
            .iter()
            .cloned()
            .map(|mut i| {
                i.selected = true;
                i
            })
            .collect()
    }

    #[test]
    fn installer_and_backup_names() {
        for n in ["a.AppImage", "x.zip", "y.tar.gz", "linux-6.1-1-x86_64.pkg.tar.zst", "w.iso", "setup.EXE", "z.deb"] {
            assert!(is_installer(n), "{n}");
        }
        for n in ["notes.txt", "photo.jpg", "taro", "report.pdf"] {
            assert!(!is_installer(n), "{n}");
        }
        for n in ["foo.bak", "hypr.bak-20261109-204500", ".config-backup-2024", "init.vim~", "x.orig", "a.backup"] {
            assert!(is_backup_name(n), "{n}");
        }
        for n in ["bakery", "~", "backpack", "config"] {
            assert!(!is_backup_name(n), "{n}");
        }
    }

    #[test]
    fn downloads_offers_old_installers_and_trashes_only_those() {
        let home = test_dir("left-downloads");
        let dl = home.join("Downloads");
        test_file(&dl.join("old.AppImage"), 3000, 40);
        test_file(&dl.join("new.zip"), 100, 2);
        test_file(&dl.join("old-photo.jpg"), 100, 400);
        let runner = FakeRunner::ok();
        let env = Env::rooted(home.clone(), &runner);
        let p = DownloadLeftovers::default();
        let s = &p.scan(&env, &AtomicBool::new(false))[0];
        assert_eq!(s.items.len(), 1);
        assert!(s.items[0].label.starts_with("old.AppImage · changed 40 days ago"), "{}", s.items[0].label);
        assert!(!s.items[0].selected);
        let mut items = select_all(&s.items);
        items.push(Item { label: "x".into(), path: Some(dl.join("old-photo.jpg")), bytes: 0, selected: true });
        let plan = p.plan(&items, &env);
        assert_eq!(plan.actions, vec![Action::TrashPath(dl.join("old.AppImage"))]);
    }

    #[test]
    fn downloads_follows_user_dirs() {
        let home = test_dir("left-userdirs");
        fs::create_dir_all(home.join(".config")).unwrap();
        fs::write(home.join(".config/user-dirs.dirs"), "XDG_DOWNLOAD_DIR=\"$HOME/Fetch\"\n").unwrap();
        let runner = FakeRunner::ok();
        let env = Env::rooted(home.clone(), &runner);
        assert_eq!(downloads_dir(&env), home.join("Fetch"));
        fs::write(home.join(".config/user-dirs.dirs"), "XDG_DOWNLOAD_DIR=\"$HOME/\"\n").unwrap();
        assert_eq!(downloads_dir(&env), home.join("Downloads"), "never the whole home folder");
    }

    #[test]
    fn backups_trash_links_not_their_targets() {
        let home = test_dir("left-backups");
        test_file(&home.join(".config/hypr.bak-2024/hyprland.conf"), 500, 30);
        test_file(&home.join("real-kitty/kitty.conf"), 10, 30);
        symlink(home.join("real-kitty"), home.join(".config/kitty.bak-2024")).unwrap();
        let old = SystemTime::now() - Duration::from_secs(30 * 86400);
        let secs = old.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() as i64;
        let tv = nix::sys::time::TimeVal::new(secs, 0);
        nix::sys::stat::lutimes(&home.join(".config/kitty.bak-2024"), &tv, &tv).unwrap();
        test_file(&home.join(".config/kitty/kitty.conf"), 10, 30);
        test_file(&home.join("backup/old.tar"), 200, 30);
        test_file(&home.join(".app.json.backup"), 200, 0); // rewritten by its app today
        age_paths(&[home.join(".config/hypr.bak-2024"), home.join("backup")], 30);
        let runner = FakeRunner::ok();
        let env = Env::rooted(home.clone(), &runner);
        let s = &ConfigBackups.scan(&env, &AtomicBool::new(false))[0];
        let labels: Vec<&str> = s.items.iter().map(|i| i.label.split(" · ").next().unwrap()).collect();
        assert_eq!(
            labels,
            vec![
                "~/.config/hypr.bak-2024",
                "~/.config/kitty.bak-2024 (link only; what it points to stays)",
                "~/backup"
            ]
        );
        assert_eq!(s.items[0].bytes, 500);
        let plan = ConfigBackups.plan(&select_all(&s.items), &env);
        assert_eq!(plan.actions.len(), 3);
        assert!(plan.actions.iter().all(|a| matches!(a, Action::TrashPath(_))));
        let forged = vec![Item { label: "x".into(), path: Some(home.join(".config/kitty")), bytes: 0, selected: true }];
        assert!(ConfigBackups.plan(&forged, &env).actions.is_empty());
    }

    #[test]
    fn venvs_need_pyvenv_cfg_and_are_removed_whole() {
        let home = test_dir("left-venvs");
        let data = home.join(".local/share");
        test_file(&data.join("tool-venv/pyvenv.cfg"), 10, 50);
        test_file(&data.join("tool-venv/lib/big.so"), 4000, 50);
        test_file(&data.join("not-a-venv/file"), 10, 50);
        test_file(&data.join("myapp/pyvenv.cfg"), 10, 50); // name does not say venv
        test_file(&home.join(".virtualenvs/proj/pyvenv.cfg"), 10, 50);
        let runner = FakeRunner::ok();
        let env = Env::rooted(home.clone(), &runner);
        let s = &PythonVenvs.scan(&env, &AtomicBool::new(false))[0];
        let labels: Vec<&str> = s.items.iter().map(|i| i.label.split(" · ").next().unwrap()).collect();
        assert_eq!(labels, vec!["~/.local/share/tool-venv", "~/.virtualenvs/proj"]);
        let plan = PythonVenvs.plan(&select_all(&s.items[..1]), &env);
        let out = PythonVenvs.run(&plan, &env, &AtomicBool::new(false), &|_| {});
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!(out.freed, 4010);
        assert!(!data.join("tool-venv").exists());
        assert!(data.join("myapp").exists());
    }

    #[test]
    fn app_caches_empty_cache_folders_only() {
        let home = test_dir("left-apps");
        let c = home.join(".config");
        test_file(&c.join("discord/Cache/Cache_Data/a"), 2 << 20, 0);
        test_file(&c.join("discord/Service Worker/CacheStorage/b"), 1 << 20, 0);
        test_file(&c.join("discord/Local Storage/leveldb/keep"), 3 << 20, 0);
        test_file(&c.join("discord/settings.json"), 10, 0);
        test_file(&c.join("tiny/GPUCache/x"), 10, 0);
        // A cache folder that is a link to somewhere else is not followed.
        test_file(&home.join("elsewhere/precious"), 2 << 20, 0);
        fs::create_dir_all(c.join("linked")).unwrap();
        symlink(home.join("elsewhere"), c.join("linked/Cache")).unwrap();
        let runner = FakeRunner::ok();
        let env = Env::rooted(home.clone(), &runner);
        let s = &AppCaches.scan(&env, &AtomicBool::new(false))[0];
        let got: Vec<_> = s.items.iter().map(|i| (i.label.as_str(), i.bytes)).collect();
        assert_eq!(got, vec![("discord", 3 << 20)]);
        let plan = AppCaches.plan(&s.items, &env);
        let out = AppCaches.run(&plan, &env, &AtomicBool::new(false), &|_| {});
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!(out.freed, 3 << 20);
        assert!(c.join("discord/Cache").is_dir() && fs::read_dir(c.join("discord/Cache")).unwrap().next().is_none());
        assert!(c.join("discord/Local Storage/leveldb/keep").exists());
        assert!(c.join("discord/settings.json").exists());
        assert!(home.join("elsewhere/precious").exists());
    }
}
