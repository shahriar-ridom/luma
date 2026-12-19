//! Caches that live in fixed folders: download and build caches of developer
//! tools, browser caches, shader caches, model downloads and the like. Each
//! one is a folder its program fills again when needed, so its whole content
//! may go. Only folders from the fixed lists below are ever touched: the plan
//! is rebuilt from the environment, never from paths in the selection.

use std::{
    collections::HashSet,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

use crate::core::{
    diskmgr::{Action, CleanupProvider, Env, Item, Outcome, Plan, Risk, Scope, Suggestion, safety::PathPolicy},
    metadata::dir_stats,
};

#[derive(Clone, Copy)]
enum Base {
    Home,
    /// `$XDG_CACHE_HOME`
    Cache,
    /// `$XDG_DATA_HOME`
    Data,
}

pub struct Entry {
    label: &'static str,
    base: Base,
    rel: &'static str,
    /// Off for caches that are slow or large to fetch again, or that hold
    /// something the user may miss.
    preselect: bool,
    /// Program names (as in `/proc/<pid>/comm`) that keep this folder open.
    /// While one runs the entry is not pre-selected.
    users: &'static [&'static str],
}

const fn e(label: &'static str, base: Base, rel: &'static str, preselect: bool) -> Entry {
    Entry { label, base, rel, preselect, users: &[] }
}

const fn used_by(label: &'static str, rel: &'static str, users: &'static [&'static str]) -> Entry {
    Entry { label, base: Base::Cache, rel, preselect: true, users }
}

const DEV: &[Entry] = &[
    e("npm", Base::Home, ".npm/_cacache", true),
    e("pip", Base::Cache, "pip", true),
    e("uv", Base::Cache, "uv", true),
    e("uv-installed Python versions (downloaded again when needed)", Base::Data, "uv/python", false),
    e("Yarn", Base::Cache, "yarn", true),
    e("pnpm metadata", Base::Cache, "pnpm", true),
    e("pnpm package store (downloaded again on the next install)", Base::Data, "pnpm/store", false),
    e("Bun", Base::Home, ".bun/install/cache", true),
    e("node-gyp headers", Base::Cache, "node-gyp", true),
    e("Deno", Base::Cache, "deno", true),
    e("Poetry", Base::Cache, "pypoetry", true),
    e("Conda packages", Base::Home, ".conda/pkgs", true),
    e("Go build cache", Base::Cache, "go-build", true),
    e("Go modules (downloaded again on the next build)", Base::Home, "go/pkg/mod", false),
    e("Cargo downloaded crates", Base::Home, ".cargo/registry/cache", true),
    e("Cargo unpacked sources", Base::Home, ".cargo/registry/src", true),
    e("Cargo Git checkouts", Base::Home, ".cargo/git/checkouts", true),
    e("Cargo Git databases", Base::Home, ".cargo/git/db", true),
    e("rustup downloads", Base::Home, ".rustup/downloads", true),
    e("rustup temporary files", Base::Home, ".rustup/tmp", true),
    e("ccache", Base::Cache, "ccache", true),
    e("ccache (old location)", Base::Home, ".ccache", false),
    e("sccache", Base::Cache, "sccache", true),
    e("paru build files", Base::Cache, "paru/clone", true),
    e("yay build files", Base::Cache, "yay", true),
    e("Gradle (downloaded again on the next build)", Base::Home, ".gradle/caches", false),
    e("Maven repository (downloaded again on the next build)", Base::Home, ".m2/repository", false),
    e("Playwright browsers (downloaded again when tests run)", Base::Cache, "ms-playwright", false),
    e("Puppeteer browsers (downloaded again when tests run)", Base::Cache, "puppeteer", false),
    e("Cypress app (downloaded again when tests run)", Base::Cache, "Cypress", false),
];

const BROWSERS: &[Entry] = &[
    used_by("Google Chrome", "google-chrome", &["chrome"]),
    used_by("Chromium", "chromium", &["chromium"]),
    used_by("Brave", "BraveSoftware", &["brave"]),
    used_by("Firefox", "mozilla", &["firefox", "firefox-bin"]),
    used_by("LibreWolf", "librewolf", &["librewolf"]),
    used_by("Zen", "zen", &["zen", "zen-bin"]),
    used_by("Vivaldi", "vivaldi", &["vivaldi-bin"]),
    used_by("Microsoft Edge", "microsoft-edge", &["msedge"]),
    used_by("Opera", "opera", &["opera"]),
];

const SHADERS: &[Entry] = &[
    e("Mesa shader cache", Base::Cache, "mesa_shader_cache", false),
    e("Mesa shader database", Base::Cache, "mesa_shader_cache_db", false),
    e("RADV built-in shaders", Base::Cache, "radv_builtin_shaders", false),
    e("NVIDIA shader cache", Base::Cache, "nvidia", false),
    e("NVIDIA shader cache (old location)", Base::Home, ".nv/GLCache", false),
    e("AMD shader cache", Base::Cache, "AMD", false),
];

const AI: &[Entry] = &[
    // Only the downloads: the folder also holds the login token.
    e("Hugging Face models", Base::Cache, "huggingface/hub", false),
    e("Hugging Face datasets", Base::Cache, "huggingface/datasets", false),
    e("Hugging Face Xet chunks", Base::Cache, "huggingface/xet", false),
    e("PyTorch hub models", Base::Cache, "torch", false),
    e("Claude desktop VM bundles", Base::Home, ".config/Claude/vm_bundles", false),
];

const DESKTOP: &[Entry] = &[
    e("Font cache (rebuilt automatically)", Base::Cache, "fontconfig", true),
    e("Clipboard history (copied items are forgotten)", Base::Cache, "cliphist", false),
];

/// Top-level folders of `~/.cache` these providers own, so the general cache
/// cleanup does not offer the same files twice.
pub const CACHE_TOPS: &[&str] = &[
    "pip",
    "uv",
    "yarn",
    "pnpm",
    "node-gyp",
    "deno",
    "pypoetry",
    "go-build",
    "ccache",
    "sccache",
    "paru",
    "yay",
    "ms-playwright",
    "puppeteer",
    "Cypress",
    "google-chrome",
    "chromium",
    "BraveSoftware",
    "mozilla",
    "librewolf",
    "zen",
    "vivaldi",
    "microsoft-edge",
    "opera",
    "mesa_shader_cache",
    "mesa_shader_cache_db",
    "radv_builtin_shaders",
    "nvidia",
    "AMD",
    "huggingface",
    "torch",
    "fontconfig",
    "cliphist",
];

/// Settings that live inside some cache folders (ccache's old layout); they
/// are never removed with the cache.
const KEEP: &[&str] = &["ccache.conf"];

/// Below this a cache is not worth a row.
const MIN_BYTES: u64 = 1 << 20;

impl Entry {
    fn dir(&self, env: &Env) -> PathBuf {
        match self.base {
            Base::Home => env.home.join(self.rel),
            Base::Cache => env.cache_dir.join(self.rel),
            Base::Data => env.data_dir.join(self.rel),
        }
    }
}

/// A real folder, not a link to one somewhere else.
fn is_plain_dir(p: &std::path::Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// Names of running programs, from `<sys>/proc/*/comm`.
pub fn running_programs(env: &Env) -> HashSet<String> {
    fs::read_dir(env.sys.join("proc"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|e| fs::read_to_string(e.path().join("comm")).ok())
        .map(|s| s.trim().to_string())
        .collect()
}

pub struct FolderCaches {
    id: &'static str,
    title: &'static str,
    detail: &'static str,
    entries: &'static [Entry],
}

impl FolderCaches {
    pub fn dev() -> Self {
        Self {
            id: "dev-caches",
            title: "Developer and package tool caches",
            detail: "Downloads and build files kept by npm, pip, Cargo, Go, AUR helpers and similar tools. They are fetched again when needed.",
            entries: DEV,
        }
    }

    pub fn browsers() -> Self {
        Self {
            id: "browser-caches",
            title: "Browser caches",
            detail: "Saved copies of web pages and images. Logins, history and bookmarks are kept elsewhere and stay.",
            entries: BROWSERS,
        }
    }

    pub fn shaders() -> Self {
        Self {
            id: "shader-caches",
            title: "Graphics shader caches",
            detail: "Compiled shaders for games and apps. They are rebuilt on the next start, which can stutter for a while.",
            entries: SHADERS,
        }
    }

    pub fn ai() -> Self {
        Self {
            id: "ai-caches",
            title: "AI models and VM bundles",
            detail: "Downloaded models and virtual machine images. Large and slow to fetch again, so nothing is ticked.",
            entries: AI,
        }
    }

    pub fn desktop() -> Self {
        Self {
            id: "desktop-caches",
            title: "Desktop caches",
            detail: "Font cache and clipboard history.",
            entries: DESKTOP,
        }
    }

    fn policy(&self, env: &Env) -> PathPolicy {
        let roots = self.entries.iter().map(|e| e.dir(env)).filter(|d| is_plain_dir(d)).collect();
        PathPolicy::new(roots, std::time::Duration::ZERO)
    }
}

impl CleanupProvider for FolderCaches {
    fn id(&self) -> &'static str {
        self.id
    }

    fn available(&self, env: &Env) -> bool {
        self.entries.iter().any(|e| is_plain_dir(&e.dir(env)))
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let running =
            if self.entries.iter().any(|e| !e.users.is_empty()) { running_programs(env) } else { HashSet::new() };
        let mut items = vec![];
        let mut busy = vec![];
        for entry in self.entries {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let dir = entry.dir(env);
            if !is_plain_dir(&dir) {
                continue;
            }
            let bytes = dir_stats(&dir, cancel).bytes;
            if bytes < MIN_BYTES {
                continue;
            }
            let in_use = entry.users.iter().any(|u| running.contains(*u));
            if in_use {
                busy.push(entry.label);
            }
            items.push(Item {
                label: entry.label.into(),
                path: Some(dir),
                bytes,
                selected: entry.preselect && !in_use,
            });
        }
        if items.is_empty() {
            return vec![];
        }
        let mut detail = self.detail.to_string();
        if !busy.is_empty() {
            detail.push_str(&format!(" {} is open: close it first, or it may write the cache again.", busy.join(", ")));
        }
        vec![Suggestion {
            id: self.id.into(),
            title: self.title.into(),
            detail,
            est_bytes: Some(items.iter().map(|i| i.bytes).sum()),
            risk: Risk::Safe,
            scope: Scope::User,
            items,
            hint: None,
            choice: false,
        }]
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        let actions = self
            .entries
            .iter()
            .filter(|e| selection.iter().any(|i| i.selected && i.label == e.label))
            .map(|e| e.dir(env))
            .filter(|d| is_plain_dir(d))
            .flat_map(|d| {
                let mut kids: Vec<PathBuf> = fs::read_dir(&d)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|e| !KEEP.contains(&&*e.file_name().to_string_lossy()))
                    .map(|e| e.path())
                    .collect();
                kids.sort();
                kids
            })
            .map(Action::RemovePath)
            .collect();
        Plan { actions }
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        // Caches are judged as a whole, not by age: the tool may have touched
        // them yesterday and still fetch everything again.
        super::execute(plan, env, cancel, progress, &self.policy(env), false)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{test_dir, test_file};
    use super::*;
    use crate::core::diskmgr::exec::FakeRunner;

    #[test]
    fn offers_known_caches_and_preselects_only_cheap_ones() {
        let home = test_dir("dev-scan");
        test_file(&home.join(".npm/_cacache/content/a"), 2 << 20, 0);
        test_file(&home.join(".gradle/caches/modules/b"), 3 << 20, 0);
        test_file(&home.join(".cache/pip/http/c"), 10, 0); // too small
        test_file(&home.join(".cache/other/d"), 5 << 20, 0); // not ours
        let runner = FakeRunner::ok();
        let env = Env::rooted(home, &runner);
        let s = &FolderCaches::dev().scan(&env, &AtomicBool::new(false))[0];
        let got: Vec<_> = s.items.iter().map(|i| (i.label.as_str(), i.selected)).collect();
        assert_eq!(got, vec![("npm", true), ("Gradle (downloaded again on the next build)", false)]);
        assert_eq!(s.est_bytes, Some(5 << 20));
        assert_eq!(s.scope, Scope::User);
        assert!(runner.calls().is_empty());
    }

    #[test]
    fn clean_empties_the_folder_even_when_recent_and_keeps_it() {
        let home = test_dir("dev-run");
        test_file(&home.join(".npm/_cacache/content/a"), 2 << 20, 0);
        test_file(&home.join(".npm/_cacache/index"), 100, 0);
        test_file(&home.join(".npm/keep-me"), 7, 0);
        let runner = FakeRunner::ok();
        let env = Env::rooted(home.clone(), &runner);
        let s = &FolderCaches::dev().scan(&env, &AtomicBool::new(false))[0];
        let plan = FolderCaches::dev().plan(&s.items, &env);
        assert_eq!(plan.actions.len(), 2);
        let out = FolderCaches::dev().run(&plan, &env, &AtomicBool::new(false), &|_| {});
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!(out.freed, (2 << 20) + 100);
        let cache = home.join(".npm/_cacache");
        assert!(cache.is_dir() && fs::read_dir(&cache).unwrap().next().is_none());
        assert!(home.join(".npm/keep-me").exists());
    }

    #[test]
    fn plan_ignores_forged_paths_and_unselected_items() {
        let home = test_dir("dev-forge");
        test_file(&home.join(".npm/_cacache/a"), 2 << 20, 0);
        test_file(&home.join("Documents/precious"), 10, 0);
        let runner = FakeRunner::ok();
        let env = Env::rooted(home.clone(), &runner);
        let forged = vec![Item { label: "npm".into(), path: Some(home.join("Documents")), bytes: 0, selected: true }];
        let plan = FolderCaches::dev().plan(&forged, &env);
        assert_eq!(plan.actions, vec![Action::RemovePath(home.join(".npm/_cacache/a"))]);
        let off = vec![Item { label: "npm".into(), path: None, bytes: 0, selected: false }];
        assert!(FolderCaches::dev().plan(&off, &env).actions.is_empty());
        let rogue = Plan { actions: vec![Action::RemovePath(home.join("Documents/precious"))] };
        let out = FolderCaches::dev().run(&rogue, &env, &AtomicBool::new(false), &|_| {});
        assert_eq!(out.errors.len(), 1);
        assert!(home.join("Documents/precious").exists());
    }

    #[test]
    fn a_running_browser_keeps_its_cache_unticked() {
        let home = test_dir("dev-browser");
        test_file(&home.join(".cache/zen/profile/cache2/a"), 2 << 20, 0);
        test_file(&home.join(".cache/google-chrome/Default/b"), 2 << 20, 0);
        let runner = FakeRunner::ok();
        let env = Env::rooted(home.clone(), &runner);
        fs::create_dir_all(env.sys.join("proc/4242")).unwrap();
        fs::write(env.sys.join("proc/4242/comm"), "zen\n").unwrap();
        fs::create_dir_all(env.sys.join("proc/self-not-a-pid")).unwrap();
        let s = &FolderCaches::browsers().scan(&env, &AtomicBool::new(false))[0];
        let got: Vec<_> = s.items.iter().map(|i| (i.label.as_str(), i.selected)).collect();
        assert_eq!(got, vec![("Google Chrome", true), ("Zen", false)]);
        assert!(s.detail.contains("Zen is open"), "{}", s.detail);
        let plan = FolderCaches::browsers().plan(&s.items, &env);
        let out = FolderCaches::browsers().run(&plan, &env, &AtomicBool::new(false), &|_| {});
        assert_eq!(out.freed, 2 << 20);
        assert!(home.join(".cache/zen/profile/cache2/a").exists());
        assert!(home.join(".cache/google-chrome").is_dir());
        assert!(!home.join(".cache/google-chrome/Default").exists());
    }

    #[test]
    fn read_only_go_modules_are_removed_too() {
        use std::os::unix::fs::PermissionsExt;
        let home = test_dir("dev-gomod");
        let m = home.join("go/pkg/mod/example.com/x@v1");
        test_file(&m.join("x.go"), 2 << 20, 0);
        // Go makes its module cache read-only.
        fs::set_permissions(m.join("x.go"), fs::Permissions::from_mode(0o444)).unwrap();
        fs::set_permissions(&m, fs::Permissions::from_mode(0o555)).unwrap();
        let runner = FakeRunner::ok();
        let env = Env::rooted(home.clone(), &runner);
        let p = FolderCaches::dev();
        let s = &p.scan(&env, &AtomicBool::new(false))[0];
        let mut items = s.items.clone();
        assert!(!items[0].selected, "Go modules are not ticked by default");
        items[0].selected = true;
        let out = p.run(&p.plan(&items, &env), &env, &AtomicBool::new(false), &|_| {});
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert!(!home.join("go/pkg/mod/example.com").exists());
    }

    #[test]
    fn every_cache_entry_is_kept_out_of_the_age_based_cleanup() {
        for e in [DEV, BROWSERS, SHADERS, AI, DESKTOP].iter().flat_map(|l| l.iter()) {
            if matches!(e.base, Base::Cache) {
                let top = e.rel.split('/').next().unwrap();
                assert!(CACHE_TOPS.contains(&top), "{} would be offered twice", e.rel);
            }
        }
    }

    #[test]
    fn settings_inside_caches_and_tokens_stay() {
        let home = test_dir("dev-keep");
        test_file(&home.join(".ccache/a/b/obj"), 2 << 20, 0);
        test_file(&home.join(".ccache/ccache.conf"), 20, 0);
        test_file(&home.join(".cache/huggingface/hub/models--x/blob"), 2 << 20, 0);
        test_file(&home.join(".cache/huggingface/token"), 20, 0);
        let runner = FakeRunner::ok();
        let env = Env::rooted(home.clone(), &runner);
        for p in [FolderCaches::dev(), FolderCaches::ai()] {
            let s = &p.scan(&env, &AtomicBool::new(false))[0];
            assert!(s.items.iter().all(|i| !i.selected), "{}", p.id);
            let mut items = s.items.clone();
            items.iter_mut().for_each(|i| i.selected = true);
            let out = p.run(&p.plan(&items, &env), &env, &AtomicBool::new(false), &|_| {});
            assert!(out.errors.is_empty(), "{:?}", out.errors);
        }
        assert!(home.join(".ccache/ccache.conf").exists() && !home.join(".ccache/a").exists());
        assert!(home.join(".cache/huggingface/token").exists());
        assert!(!home.join(".cache/huggingface/hub/models--x").exists());
    }

    #[test]
    fn every_cache_top_belongs_to_a_cache_entry() {
        for top in CACHE_TOPS {
            let owned = [DEV, BROWSERS, SHADERS, AI, DESKTOP]
                .iter()
                .flat_map(|l| l.iter())
                .any(|e| matches!(e.base, Base::Cache) && e.rel.split('/').next() == Some(*top));
            assert!(owned, "{top}");
        }
    }

    #[test]
    fn a_linked_cache_folder_is_left_alone() {
        let home = test_dir("dev-link");
        test_file(&home.join("elsewhere/a"), 2 << 20, 0);
        fs::create_dir_all(home.join(".npm")).unwrap();
        std::os::unix::fs::symlink(home.join("elsewhere"), home.join(".npm/_cacache")).unwrap();
        let runner = FakeRunner::ok();
        let env = Env::rooted(home, &runner);
        assert!(FolderCaches::dev().scan(&env, &AtomicBool::new(false)).is_empty());
    }
}
