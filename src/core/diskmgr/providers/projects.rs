//! Build output and installed dependencies of projects nobody has touched for
//! a while: `node_modules`, Cargo `target`, Python `.venv`, `dist`. Each one is
//! made again by the project's own install or build command. Review only:
//! nothing is pre-selected, and every path is checked again when planned.

use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime},
};

use crate::core::{
    diskmgr::{Action, CleanupProvider, Env, Item, Outcome, Plan, Risk, Scope, Suggestion, safety::PathPolicy},
    metadata::dir_stats,
};

/// How deep below the home folder projects are looked for.
const MAX_DEPTH: usize = 8;
/// Below this an artifact folder is not worth a row.
const MIN_BYTES: u64 = 10 << 20;
const MAX_ITEMS: usize = 200;

/// What a folder is, judged by what is next to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    NodeModules,
    CargoTarget,
    PythonVenv,
    JsDist,
}

impl Kind {
    fn what(self) -> &'static str {
        match self {
            Self::NodeModules => "npm install",
            Self::CargoTarget => "cargo build",
            Self::PythonVenv => "a new virtual environment",
            Self::JsDist => "the build script",
        }
    }
}

/// `dir` (a child of `project`) as build output, if it really is one.
pub fn artifact_kind(project: &Path, dir: &Path) -> Option<Kind> {
    if !fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return None;
    }
    let has = |n: &str| project.join(n).is_file();
    match dir.file_name()?.to_str()? {
        "node_modules" if has("package.json") => Some(Kind::NodeModules),
        "target"
            if has("Cargo.toml") && (dir.join("CACHEDIR.TAG").is_file() || dir.join(".rustc_info.json").is_file()) =>
        {
            Some(Kind::CargoTarget)
        }
        ".venv" | "venv" | ".env" | "env" if dir.join("pyvenv.cfg").is_file() => Some(Kind::PythonVenv),
        "dist" if has("package.json") && has_build_script(&project.join("package.json")) => Some(Kind::JsDist),
        _ => None,
    }
}

/// A package.json with a `build` script, so `dist` can be made again.
fn has_build_script(pkg: &Path) -> bool {
    fs::read_to_string(pkg)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .is_some_and(|v| v.pointer("/scripts/build").is_some())
}

const ARTIFACT_NAMES: &[&str] = &["node_modules", "target", ".venv", "venv", ".env", "env", "dist"];

/// How many entries of a project are looked at to date its last change.
const PROJECT_SCAN_LIMIT: usize = 20_000;

/// When the project itself last changed: the newest of its own files and
/// folders at any depth, and Git's index and HEAD. Build output, dependency
/// trees and `.git` are left out. A project too big to walk within
/// [`PROJECT_SCAN_LIMIT`] entries counts as changed now, so it is never
/// called idle on partial evidence.
pub fn last_change(project: &Path) -> Option<SystemTime> {
    let mut newest = [".git/index", ".git/HEAD", ".git/FETCH_HEAD"]
        .into_iter()
        .filter_map(|g| fs::metadata(project.join(g)).ok()?.modified().ok())
        .max();
    let mut seen = 0usize;
    let mut stack = vec![project.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            seen += 1;
            if seen > PROJECT_SCAN_LIMIT {
                return Some(SystemTime::now());
            }
            let n = e.file_name();
            let n = n.to_string_lossy();
            let artifact = dir == project && ARTIFACT_NAMES.contains(&n.as_ref());
            if artifact || n == ".git" || n == "node_modules" {
                continue;
            }
            let Ok(md) = fs::symlink_metadata(e.path()) else { continue };
            newest = newest.max(md.modified().ok());
            if md.is_dir() {
                stack.push(e.path());
            }
        }
    }
    newest
}

pub struct ProjectArtifacts {
    pub idle_days: u64,
}

impl Default for ProjectArtifacts {
    fn default() -> Self {
        Self { idle_days: 30 }
    }
}

impl ProjectArtifacts {
    fn idle(&self, project: &Path) -> bool {
        let limit = Duration::from_secs(self.idle_days * 86400);
        last_change(project).and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|age| age >= limit)
    }

    /// Still an artifact of an idle project, right now.
    fn still_ok(&self, env: &Env, path: &Path) -> bool {
        let Some(project) = path.parent() else { return false };
        path.starts_with(&env.home) && artifact_kind(project, path).is_some() && self.idle(project)
    }

    fn find(&self, env: &Env, cancel: &AtomicBool) -> Vec<(PathBuf, Kind)> {
        let Ok(root_dev) = fs::metadata(&env.home).map(|m| m.dev()) else { return vec![] };
        let mut found = vec![];
        let mut stack = vec![(env.home.clone(), 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            if cancel.load(Ordering::Relaxed) {
                return vec![];
            }
            let Ok(rd) = fs::read_dir(&dir) else { continue };
            let mut idle = None;
            for e in rd.flatten() {
                let path = e.path();
                let Ok(md) = fs::symlink_metadata(&path) else { continue };
                if !md.is_dir() || md.dev() != root_dev {
                    continue;
                }
                if let Some(kind) = artifact_kind(&dir, &path) {
                    if *idle.get_or_insert_with(|| self.idle(&dir)) {
                        found.push((path, kind));
                    }
                    continue;
                }
                let name = e.file_name();
                let name = name.to_string_lossy();
                // Hidden folders hold settings and app data, not projects;
                // dependency trees hold no projects of their own.
                if name.starts_with('.') || name == "node_modules" || depth + 1 >= MAX_DEPTH {
                    continue;
                }
                stack.push((path, depth + 1));
            }
        }
        found
    }
}

impl CleanupProvider for ProjectArtifacts {
    fn id(&self) -> &'static str {
        "project-artifacts"
    }

    fn available(&self, env: &Env) -> bool {
        env.home.is_dir()
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let mut items: Vec<Item> = self
            .find(env, cancel)
            .into_iter()
            .filter_map(|(p, kind)| {
                let bytes = dir_stats(&p, cancel).bytes;
                (bytes >= MIN_BYTES).then(|| Item {
                    label: format!(
                        "~/{} · made again by {}",
                        p.strip_prefix(&env.home).unwrap_or(&p).display(),
                        kind.what()
                    ),
                    path: Some(p),
                    bytes,
                    selected: false,
                })
            })
            .collect();
        if items.is_empty() || cancel.load(Ordering::Relaxed) {
            return vec![];
        }
        items.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.label.cmp(&b.label)));
        items.truncate(MAX_ITEMS);
        vec![Suggestion {
            id: "project-artifacts".into(),
            title: "Build folders of inactive projects".into(),
            detail: format!(
                "node_modules, target, .venv and dist folders in projects not changed for {} days. The project's install or build command makes them again.",
                self.idle_days
            ),
            est_bytes: Some(items.iter().map(|i| i.bytes).sum()),
            risk: Risk::Review,
            scope: Scope::User,
            items,
            hint: None,
            choice: false,
        }]
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        let actions = selection
            .iter()
            .filter(|i| i.selected)
            .filter_map(|i| i.path.clone())
            .filter(|p| self.still_ok(env, p))
            .map(Action::RemovePath)
            .collect();
        Plan { actions }
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        // The project's age was judged when planning; the folders themselves
        // can be fresh (npm touches node_modules on every install).
        let policy = PathPolicy::new(vec![env.home.clone()], Duration::ZERO);
        super::execute(plan, env, cancel, progress, &policy, false)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{test_dir, test_file};
    use super::*;
    use crate::core::diskmgr::exec::FakeRunner;

    /// Back-date every entry directly in `dir`.
    fn age_dir(dir: &Path, days: u64) {
        let t = SystemTime::now() - Duration::from_secs(days * 86400);
        for e in fs::read_dir(dir).unwrap().flatten() {
            let f = fs::File::open(e.path()).unwrap();
            let _ = f.set_times(fs::FileTimes::new().set_modified(t).set_accessed(t));
        }
    }

    fn project(home: &Path, rel: &str, marker: &str, days: u64) -> PathBuf {
        let p = home.join(rel);
        test_file(&p.join(marker), 100, days);
        p
    }

    #[test]
    fn finds_artifacts_only_in_idle_projects() {
        let home = test_dir("proj-find");
        let old_js = project(&home, "code/old-site", "package.json", 90);
        test_file(&old_js.join("node_modules/react/index.js"), 11 << 20, 90);
        let new_js = project(&home, "code/new-site", "package.json", 1);
        test_file(&new_js.join("node_modules/vue/index.js"), 11 << 20, 1);
        let rs = project(&home, "code/old-rs", "Cargo.toml", 90);
        test_file(&rs.join("target/CACHEDIR.TAG"), 10, 90);
        test_file(&rs.join("target/debug/bin"), 11 << 20, 90);
        // A "target" folder without Cargo's marker is somebody's data.
        let fake = project(&home, "docs/archery", "Cargo.toml", 90);
        test_file(&fake.join("target/scores.csv"), 11 << 20, 90);
        // node_modules inside node_modules is not a project of its own.
        test_file(&old_js.join("node_modules/x/package.json"), 10, 90);
        test_file(&old_js.join("node_modules/x/node_modules/y/z"), 11 << 20, 90);
        // Hidden folders are skipped.
        let hidden = project(&home, ".local/share/thing", "package.json", 90);
        test_file(&hidden.join("node_modules/a"), 11 << 20, 90);
        for d in [&old_js, &new_js, &rs, &fake] {
            age_dir(d, if d == &new_js { 1 } else { 90 });
        }
        let runner = FakeRunner::ok();
        let env = Env::rooted(home.clone(), &runner);
        let p = ProjectArtifacts::default();
        let s = &p.scan(&env, &AtomicBool::new(false))[0];
        let mut got: Vec<_> = s.items.iter().map(|i| i.path.clone().unwrap()).collect();
        got.sort();
        assert_eq!(got, vec![rs.join("target"), old_js.join("node_modules")]);
        assert!(s.items.iter().all(|i| !i.selected));
        assert!(s.items.iter().any(|i| i.label.contains("made again by cargo build")));
    }

    #[test]
    fn plan_rechecks_and_run_removes_whole_folders() {
        let home = test_dir("proj-run");
        let py = project(&home, "ml/exp", "train.py", 90);
        test_file(&py.join(".venv/pyvenv.cfg"), 10, 90);
        test_file(&py.join(".venv/lib/torch.so"), 11 << 20, 90);
        let js = project(&home, "web/app", "package.json", 90);
        fs::write(js.join("package.json"), r#"{"scripts":{"build":"vite build"}}"#).unwrap();
        test_file(&js.join("dist/app.js"), 11 << 20, 90);
        let nobuild = project(&home, "web/lib", "package.json", 90);
        test_file(&nobuild.join("dist/only-copy.js"), 11 << 20, 90);
        for d in [&py, &js, &nobuild] {
            age_dir(d, 90);
        }
        let runner = FakeRunner::ok();
        let env = Env::rooted(home.clone(), &runner);
        let p = ProjectArtifacts::default();
        let s = &p.scan(&env, &AtomicBool::new(false))[0];
        assert_eq!(s.items.len(), 2, "dist without a build script is kept");
        let mut items = s.items.clone();
        items.iter_mut().for_each(|i| i.selected = true);
        items.push(Item { label: "x".into(), path: Some(home.join("web")), bytes: 0, selected: true });
        items.push(Item { label: "y".into(), path: Some(nobuild.join("dist")), bytes: 0, selected: true });
        let plan = p.plan(&items, &env);
        assert_eq!(plan.actions.len(), 2, "forged paths are dropped");
        // Editing a file deep in the project after the scan makes it active again.
        test_file(&js.join("src/deep/app.ts"), 10, 90);
        age_dir(&js.join("src/deep"), 90);
        age_dir(&js.join("src"), 90);
        age_dir(&js, 90);
        assert_eq!(p.plan(&items, &env).actions.len(), 2, "still idle");
        fs::write(js.join("src/deep/app.ts"), "edited today").unwrap();
        let plan = p.plan(&items, &env);
        assert_eq!(plan.actions, vec![Action::RemovePath(py.join(".venv"))]);
        let out = p.run(&plan, &env, &AtomicBool::new(false), &|_| {});
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert!(out.freed >= 11 << 20);
        assert!(!py.join(".venv").exists() && py.join("train.py").exists());
        assert!(js.join("dist/app.js").exists());
    }
}
