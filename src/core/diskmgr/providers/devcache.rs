//! Download and build caches of developer and packaging tools: npm, pip, uv,
//! Cargo, Go, Gradle, AUR helpers and the like. Each one is a fixed folder
//! that the tool fills again on its next run, so its whole content may go.
//! Only folders from the fixed list below are ever touched: the plan is
//! rebuilt from the environment, never from paths in the selection.

use std::{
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
    Cache,
}

struct Entry {
    label: &'static str,
    base: Base,
    rel: &'static str,
    /// Off for caches that are slow or large to fetch again.
    preselect: bool,
}

const fn e(label: &'static str, base: Base, rel: &'static str, preselect: bool) -> Entry {
    Entry { label, base, rel, preselect }
}

const ENTRIES: &[Entry] = &[
    e("npm", Base::Home, ".npm/_cacache", true),
    e("pip", Base::Cache, "pip", true),
    e("uv", Base::Cache, "uv", true),
    e("Yarn", Base::Cache, "yarn", true),
    e("pnpm metadata", Base::Cache, "pnpm", true),
    e("Bun", Base::Home, ".bun/install/cache", true),
    e("node-gyp headers", Base::Cache, "node-gyp", true),
    e("Go build cache", Base::Cache, "go-build", true),
    e("Cargo downloaded crates", Base::Home, ".cargo/registry/cache", true),
    e("Cargo unpacked sources", Base::Home, ".cargo/registry/src", true),
    e("Cargo Git checkouts", Base::Home, ".cargo/git/checkouts", true),
    e("paru build files", Base::Cache, "paru/clone", true),
    e("yay build files", Base::Cache, "yay", true),
    e("Gradle (downloaded again on the next build)", Base::Home, ".gradle/caches", false),
    e("Playwright browsers (downloaded again when tests run)", Base::Cache, "ms-playwright", false),
];

/// Top-level folders of `~/.cache` this provider owns, so the general cache
/// cleanup does not offer the same files twice.
pub const CACHE_TOPS: &[&str] = &["pip", "uv", "yarn", "pnpm", "node-gyp", "go-build", "paru", "yay", "ms-playwright"];

/// Below this a cache is not worth a row.
const MIN_BYTES: u64 = 1 << 20;

impl Entry {
    fn dir(&self, env: &Env) -> PathBuf {
        match self.base {
            Base::Home => env.home.join(self.rel),
            Base::Cache => env.cache_dir.join(self.rel),
        }
    }
}

/// A real folder, not a link to one somewhere else.
fn is_plain_dir(p: &std::path::Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

#[derive(Default)]
pub struct DevCaches;

impl DevCaches {
    fn policy(env: &Env) -> PathPolicy {
        let roots = ENTRIES.iter().map(|e| e.dir(env)).filter(|d| is_plain_dir(d)).collect();
        PathPolicy::new(roots, std::time::Duration::ZERO)
    }
}

impl CleanupProvider for DevCaches {
    fn id(&self) -> &'static str {
        "dev-caches"
    }

    fn available(&self, env: &Env) -> bool {
        ENTRIES.iter().any(|e| is_plain_dir(&e.dir(env)))
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let mut items = vec![];
        for entry in ENTRIES {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let dir = entry.dir(env);
            if !is_plain_dir(&dir) {
                continue;
            }
            let bytes = dir_stats(&dir, cancel).bytes;
            if bytes >= MIN_BYTES {
                items.push(Item { label: entry.label.into(), path: Some(dir), bytes, selected: entry.preselect });
            }
        }
        if items.is_empty() {
            return vec![];
        }
        vec![Suggestion {
            id: "dev-caches".into(),
            title: "Developer and package tool caches".into(),
            detail: "Downloads and build files kept by npm, pip, Cargo, AUR helpers and similar tools. They are fetched again when needed.".into(),
            est_bytes: Some(items.iter().map(|i| i.bytes).sum()),
            risk: Risk::Safe,
            scope: Scope::User,
            items,
            hint: None,
        }]
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        let actions = ENTRIES
            .iter()
            .filter(|e| selection.iter().any(|i| i.selected && i.label == e.label))
            .map(|e| e.dir(env))
            .filter(|d| is_plain_dir(d))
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
        // Caches are judged as a whole, not by age: the tool may have touched
        // them yesterday and still fetch everything again.
        super::execute(plan, env, cancel, progress, &Self::policy(env), false)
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
        let s = &DevCaches.scan(&env, &AtomicBool::new(false))[0];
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
        let s = &DevCaches.scan(&env, &AtomicBool::new(false))[0];
        let plan = DevCaches.plan(&s.items, &env);
        assert_eq!(plan.actions.len(), 2);
        let out = DevCaches.run(&plan, &env, &AtomicBool::new(false), &|_| {});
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
        let plan = DevCaches.plan(&forged, &env);
        assert_eq!(plan.actions, vec![Action::RemovePath(home.join(".npm/_cacache/a"))]);
        let off = vec![Item { label: "npm".into(), path: None, bytes: 0, selected: false }];
        assert!(DevCaches.plan(&off, &env).actions.is_empty());
        let rogue = Plan { actions: vec![Action::RemovePath(home.join("Documents/precious"))] };
        let out = DevCaches.run(&rogue, &env, &AtomicBool::new(false), &|_| {});
        assert_eq!(out.errors.len(), 1);
        assert!(home.join("Documents/precious").exists());
    }

    #[test]
    fn a_linked_cache_folder_is_left_alone() {
        let home = test_dir("dev-link");
        test_file(&home.join("elsewhere/a"), 2 << 20, 0);
        fs::create_dir_all(home.join(".npm")).unwrap();
        std::os::unix::fs::symlink(home.join("elsewhere"), home.join(".npm/_cacache")).unwrap();
        let runner = FakeRunner::ok();
        let env = Env::rooted(home, &runner);
        assert!(DevCaches.scan(&env, &AtomicBool::new(false)).is_empty());
    }
}
