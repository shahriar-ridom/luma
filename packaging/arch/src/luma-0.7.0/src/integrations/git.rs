//! Git integration through the `git` command line (no libgit2 dependency).
//!
//! Status uses `status --porcelain=v2 --branch -z` with optional locks
//! disabled so it never interferes with the user's own git commands. Network
//! operations never prompt: they fail fast with git's message instead.

use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

/// Ordered by importance when a folder aggregates its children.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FileState {
    Ignored,
    Untracked,
    Added,
    Renamed,
    Deleted,
    Modified,
    Conflicted,
}

impl FileState {
    pub fn letter(self) -> &'static str {
        match self {
            FileState::Ignored => "I",
            FileState::Untracked => "U",
            FileState::Added => "A",
            FileState::Renamed => "R",
            FileState::Deleted => "D",
            FileState::Modified => "M",
            FileState::Conflicted => "!",
        }
    }
    pub fn css(self) -> &'static str {
        match self {
            FileState::Ignored => "fm-git-ignored",
            FileState::Untracked => "fm-git-untracked",
            FileState::Added | FileState::Renamed => "fm-git-added",
            FileState::Deleted | FileState::Conflicted => "fm-git-bad",
            FileState::Modified => "fm-git-modified",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            FileState::Ignored => "Ignored",
            FileState::Untracked => "Untracked",
            FileState::Added => "Added",
            FileState::Renamed => "Renamed",
            FileState::Deleted => "Deleted",
            FileState::Modified => "Modified",
            FileState::Conflicted => "Conflict",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Path relative to the repository root, without a trailing slash.
    pub path: String,
    pub state: FileState,
    pub staged: bool,
    pub unstaged: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RepoStatus {
    pub root: PathBuf,
    pub branch: String,
    pub detached: bool,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changes: Vec<Change>,
}

impl RepoStatus {
    pub fn count(&self, f: impl Fn(&Change) -> bool) -> usize {
        self.changes.iter().filter(|c| f(c)).count()
    }

    /// "⎇ main ↑1 ↓2 · 3 changed · 1 untracked"
    pub fn summary(&self) -> String {
        let mut s = format!("⎇ {}", self.branch);
        if self.ahead > 0 {
            s.push_str(&format!(" ↑{}", self.ahead));
        }
        if self.behind > 0 {
            s.push_str(&format!(" ↓{}", self.behind));
        }
        let changed = self.count(|c| !matches!(c.state, FileState::Untracked | FileState::Ignored));
        let untracked = self.count(|c| c.state == FileState::Untracked);
        let conflicts = self.count(|c| c.state == FileState::Conflicted);
        if conflicts > 0 {
            s.push_str(&format!(" · {conflicts} conflicts"));
        }
        if changed > 0 {
            s.push_str(&format!(" · {changed} changed"));
        }
        if untracked > 0 {
            s.push_str(&format!(" · {untracked} untracked"));
        }
        if changed + untracked == 0 {
            s.push_str(" · clean");
        }
        s
    }
}

fn base_git(root: &Path) -> Command {
    let mut c = Command::new("git");
    // A repository's own config is untrusted input (it may come from a
    // downloaded archive). Switch off the settings that run programs just
    // because we looked at the folder.
    c.args(["-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null", "-c", "protocol.ext.allow=never"]);
    c.arg("-C").arg(root);
    c.env("GIT_OPTIONAL_LOCKS", "0").env("LC_ALL", "C").env("GIT_TERMINAL_PROMPT", "0");
    c.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    c.stdin(Stdio::null());
    c
}

/// Filter commands that are safe to keep when a repository's own config
/// defines them: what `git lfs install --local` writes. They run the
/// user-installed `git-lfs`, not a program named by the repository.
const TRUSTED_FILTERS: &[(&str, &str)] = &[
    ("clean", "git-lfs clean -- %f"),
    ("smudge", "git-lfs smudge -- %f"),
    ("process", "git-lfs filter-process"),
    // `git lfs install --skip-smudge`
    ("smudge", "git-lfs smudge --skip -- %f"),
    ("process", "git-lfs filter-process --skip"),
];

/// Names of the filter drivers (`filter.<name>.clean|smudge|process`) that the
/// repository itself defines (`local`, `worktree` or `command` scope, includes
/// followed) with a command other than [`TRUSTED_FILTERS`]. Git runs these on
/// `status` and `add`, so they must not run. `None` if the config could not
/// be read.
fn repo_filter_drivers(root: &Path) -> Option<Vec<String>> {
    let mut c = base_git(root);
    c.args(["config", "--includes", "--show-scope", "--get-regexp", r"^filter\..*\.(clean|smudge|process)$"]);
    let out = output_with_timeout(c, Duration::from_secs(5))?;
    // Exit code 1 means "no matches".
    if !out.status.success() && out.status.code() != Some(1) {
        return None;
    }
    let mut names: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(scope, _)| matches!(*scope, "local" | "worktree" | "command"))
        .filter_map(|(_, kv)| {
            // "filter.<name>.<attr> <command>"; the name may contain spaces, the attribute cannot.
            let (key, value) = kv.split_once(' ').unwrap_or((kv, ""));
            let (name, attr) = key.strip_prefix("filter")?.rsplit_once('.')?;
            let trusted = TRUSTED_FILTERS.iter().any(|(a, v)| *a == attr && *v == value);
            (!trusted).then(|| name.to_string())
        })
        .collect();
    names.sort();
    names.dedup();
    Some(names)
}

/// A `git` command for `root` with the repository's own filter commands
/// blanked. Filters from the user's own config (git-lfs) keep working.
/// `None` (fail closed) if the repository's config could not be inspected.
fn git(root: &Path) -> Option<Command> {
    let drivers = repo_filter_drivers(root)?;
    let mut c = base_git(root);
    for d in drivers {
        // `d` still carries its leading dot: ".name".
        for attr in ["clean", "smudge", "process"] {
            c.arg("-c").arg(format!("filter{d}.{attr}="));
        }
        // A required filter with no command would abort instead of being skipped.
        c.arg("-c").arg(format!("filter{d}.required=false"));
    }
    Some(c)
}

const CONFIG_UNREADABLE: &str = "This repository's configuration could not be read";

/// Settings that make `commit`, `pull` or `push` start a program the
/// repository names: signing programs (used when signing is switched on, also
/// by the user's own config), credential helpers and askpass, a proxy command
/// for `git://`, and the program run for a local or SSH remote.
const PROGRAM_KEYS: &str = r"^(gpg(\..+)?\.program|gpg\.ssh\.defaultkeycommand|credential(\..+)?\.helper|core\.askpass|core\.gitproxy|remote\..+\.(uploadpack|receivepack))$";

/// Does a credential helper value name a program? `!cmd` is a shell command
/// and a path runs that file. A bare name (`store`, `cache`, `libsecret`)
/// runs the installed `git-credential-<name>`, and an empty value only resets
/// the list.
fn helper_runs_program(value: &str) -> bool {
    value.starts_with('!') || value.contains('/')
}

/// Keys from [`PROGRAM_KEYS`] that the repository itself sets (`local` or
/// `worktree` scope, includes followed). `command` scope is left out: it is
/// Luma's own `-c` flags or the user's environment. `None` if the config could
/// not be read.
fn repo_program_settings(root: &Path) -> Option<Vec<String>> {
    let mut c = base_git(root);
    c.args(["config", "--includes", "--show-scope", "--get-regexp", PROGRAM_KEYS]);
    let out = output_with_timeout(c, Duration::from_secs(5))?;
    // Exit code 1 means "no matches".
    if !out.status.success() && out.status.code() != Some(1) {
        return None;
    }
    let mut keys: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(scope, _)| matches!(*scope, "local" | "worktree"))
        .filter_map(|(_, kv)| {
            let (key, value) = kv.split_once(' ').unwrap_or((kv, ""));
            let is_helper = key.starts_with("credential.") && key.ends_with(".helper");
            (!is_helper || helper_runs_program(value)).then(|| key.to_string())
        })
        .collect();
    keys.sort();
    keys.dedup();
    Some(keys)
}

/// [`git`] for `commit`, `pull` and `push`, which can start programs that
/// the repository's own config names. Refuses (fails closed) when the
/// repository sets any of them, because its config may come from a download.
fn git_guarded(root: &Path) -> Result<Command, String> {
    let keys = repo_program_settings(root).ok_or(CONFIG_UNREADABLE)?;
    if !keys.is_empty() {
        return Err(format!(
            "This repository's own settings name programs to run ({}). Luma does not run them. \
             If you trust this repository, use a terminal.",
            keys.join(", ")
        ));
    }
    git(root).ok_or_else(|| CONFIG_UNREADABLE.to_string())
}

/// Cheap check that avoids spawning git outside repositories.
pub fn find_root_fast(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().take(40).find(|d| d.join(".git").exists()).map(Path::to_path_buf)
}

fn state_of(c: char) -> Option<FileState> {
    Some(match c {
        'M' | 'T' => FileState::Modified,
        'A' | 'C' => FileState::Added,
        'D' => FileState::Deleted,
        'R' => FileState::Renamed,
        _ => return None,
    })
}

pub fn parse_status(root: &Path, out: &[u8]) -> RepoStatus {
    let mut st = RepoStatus { root: root.to_path_buf(), ..Default::default() };
    let text = String::from_utf8_lossy(out);
    let mut toks = text.split('\0');
    while let Some(t) = toks.next() {
        if let Some(h) = t.strip_prefix("# branch.head ") {
            st.detached = h == "(detached)";
            st.branch = if st.detached { "detached HEAD".into() } else { h.to_string() };
        } else if let Some(u) = t.strip_prefix("# branch.upstream ") {
            st.upstream = Some(u.to_string());
        } else if let Some(ab) = t.strip_prefix("# branch.ab ") {
            let mut p = ab.split_whitespace();
            st.ahead = p.next().and_then(|a| a.trim_start_matches('+').parse().ok()).unwrap_or(0);
            st.behind = p.next().and_then(|b| b.trim_start_matches('-').parse().ok()).unwrap_or(0);
        } else if t.starts_with("1 ") || t.starts_with("2 ") || t.starts_with("u ") {
            let kind = t.as_bytes()[0];
            let fields: Vec<&str> = t
                .splitn(
                    match kind {
                        b'1' => 9,
                        b'2' => 10,
                        _ => 11,
                    },
                    ' ',
                )
                .collect();
            let (Some(xy), Some(path)) = (fields.get(1), fields.last()) else { continue };
            if kind == b'2' {
                toks.next(); // original path of a rename/copy
            }
            let mut ch = xy.chars();
            let (x, y) = (ch.next().unwrap_or('.'), ch.next().unwrap_or('.'));
            let state = if kind == b'u' {
                FileState::Conflicted
            } else {
                match [state_of(x), state_of(y)].into_iter().flatten().max() {
                    Some(s) => s,
                    None => continue,
                }
            };
            st.changes.push(Change {
                path: path.trim_end_matches('/').to_string(),
                state,
                staged: x != '.' && kind != b'u',
                unstaged: y != '.' || kind == b'u',
            });
        } else if let Some(p) = t.strip_prefix("? ") {
            st.changes.push(Change {
                path: p.trim_end_matches('/').to_string(),
                state: FileState::Untracked,
                staged: false,
                unstaged: true,
            });
        } else if let Some(p) = t.strip_prefix("! ") {
            st.changes.push(Change {
                path: p.trim_end_matches('/').to_string(),
                state: FileState::Ignored,
                staged: false,
                unstaged: false,
            });
        }
    }
    st
}

/// State of each direct child of `dir`, folders aggregating what is inside.
pub fn states_for_dir(st: &RepoStatus, dir: &Path) -> HashMap<String, FileState> {
    let rel = dir.strip_prefix(&st.root).unwrap_or(Path::new("")).to_string_lossy().into_owned();
    let rel = rel.trim_matches('/');
    let mut out: HashMap<String, FileState> = HashMap::new();
    let mut inherited: Option<FileState> = None;
    for c in &st.changes {
        // `dir` sits inside an untracked/ignored folder: everything inherits.
        if !rel.is_empty()
            && (rel == c.path || rel.starts_with(&format!("{}/", c.path)))
            && matches!(c.state, FileState::Untracked | FileState::Ignored)
        {
            inherited = Some(inherited.map_or(c.state, |s| s.max(c.state)));
            continue;
        }
        let rest = if rel.is_empty() { Some(c.path.as_str()) } else { c.path.strip_prefix(&format!("{rel}/")) };
        let Some(rest) = rest else { continue };
        let name = rest.split('/').next().unwrap_or(rest);
        if name.is_empty() {
            continue;
        }
        out.entry(name.to_string()).and_modify(|s| *s = (*s).max(c.state)).or_insert(c.state);
    }
    if let Some(s) = inherited {
        return HashMap::from([("*".to_string(), s)]); // sentinel: everything in this folder
    }
    out
}

/// Run `git status` in `dir`; `None` if `dir` isn't in a repository.
pub fn status(dir: &Path) -> Option<RepoStatus> {
    let root = find_root_fast(dir)?;
    let mut cmd = git(&root)?;
    cmd.args([
        "status",
        "--porcelain=v2",
        "--branch",
        "-z",
        "--ignored=traditional",
        "--untracked-files=normal",
        "--ignore-submodules=all",
    ]);
    let out = output_with_timeout(cmd, STATUS_TIMEOUT)?;
    out.status.success().then(|| parse_status(&root, &out.stdout))
}

/// Status on a huge repository or a hung network mount must not run forever.
const STATUS_TIMEOUT: Duration = Duration::from_secs(20);

/// Like `Command::output`, but kills the child after `timeout` (returns `None`).
fn output_with_timeout(mut cmd: Command, timeout: Duration) -> Option<std::process::Output> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let mut o = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = o.read_to_end(&mut buf);
        buf
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => return None,
        }
    };
    Some(std::process::Output { status, stdout: reader.join().unwrap_or_default(), stderr: Vec::new() })
}

fn run(mut cmd: Command, cancel: &AtomicBool, timeout: Duration) -> Result<String, String> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("could not run git: {e}"))?;
    let (mut o, mut e) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let ho = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = o.read_to_string(&mut s);
        s
    });
    let he = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = e.read_to_string(&mut s);
        s
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                let (out, err) = (ho.join().unwrap_or_default(), he.join().unwrap_or_default());
                return if st.success() {
                    Ok(out.trim().to_string())
                } else {
                    let msg = if err.trim().is_empty() { out } else { err };
                    Err(msg.lines().filter(|l| !l.trim().is_empty()).take(3).collect::<Vec<_>>().join("\n"))
                };
            }
            Ok(None) => {
                if cancel.load(Ordering::Relaxed) || start.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(if cancel.load(Ordering::Relaxed) {
                        "Cancelled".into()
                    } else {
                        "git took too long".into()
                    });
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

pub fn stage(root: &Path, paths: &[PathBuf]) -> Result<String, String> {
    let mut c = git(root).ok_or(CONFIG_UNREADABLE)?;
    c.args(["add", "--"]).args(paths);
    run(c, &AtomicBool::new(false), Duration::from_secs(60))
}

pub fn unstage(root: &Path, paths: &[PathBuf]) -> Result<String, String> {
    let timeout = Duration::from_secs(60);
    let has_head = {
        let mut c = git(root).ok_or(CONFIG_UNREADABLE)?;
        c.args(["rev-parse", "--verify", "-q", "HEAD"]);
        run(c, &AtomicBool::new(false), timeout).is_ok()
    };
    if has_head {
        let mut c = git(root).ok_or(CONFIG_UNREADABLE)?;
        c.args(["restore", "--staged", "--"]).args(paths);
        return run(c, &AtomicBool::new(false), timeout);
    }
    // No commits yet (nothing to restore from): drop from the index instead.
    // Only here, so a failed restore can never turn into staged deletions.
    let mut c = git(root).ok_or(CONFIG_UNREADABLE)?;
    c.args(["rm", "--cached", "-r", "-q", "--"]).args(paths);
    run(c, &AtomicBool::new(false), timeout)
}

/// Throw away uncommitted edits to tracked files. Untracked files are never touched.
pub fn discard(root: &Path, paths: &[PathBuf]) -> Result<String, String> {
    let mut c = git(root).ok_or(CONFIG_UNREADABLE)?;
    c.args(["restore", "--worktree", "--"]).args(paths);
    run(c, &AtomicBool::new(false), Duration::from_secs(60))
}

pub fn commit(root: &Path, message: &str) -> Result<String, String> {
    if message.trim().is_empty() {
        return Err("A commit message is required".into());
    }
    let mut c = git_guarded(root)?;
    c.args(["commit", "-m", message]);
    run(c, &AtomicBool::new(false), Duration::from_secs(120))
}

pub fn pull(root: &Path, cancel: &AtomicBool) -> Result<String, String> {
    let mut c = git_guarded(root)?;
    c.args(["pull", "--ff-only"]);
    run(c, cancel, Duration::from_secs(300))
}

pub fn push(root: &Path, cancel: &AtomicBool) -> Result<String, String> {
    let mut c = git_guarded(root)?;
    c.arg("push");
    run(c, cancel, Duration::from_secs(300))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sh(root: &Path, args: &[&str]) {
        let o = Command::new("git").arg("-C").arg(root).args(args).output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    }

    fn repo(name: &str) -> PathBuf {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-tmp").join(name);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        sh(&root, &["init", "-q", "-b", "main"]);
        sh(&root, &["config", "user.name", "T"]);
        sh(&root, &["config", "user.email", "t@example.com"]);
        sh(&root, &["config", "commit.gpgsign", "false"]);
        root
    }

    #[test]
    fn parses_porcelain_v2() {
        let out = b"# branch.oid abc\0# branch.head feature\0# branch.upstream origin/feature\0# branch.ab +2 -1\0\
1 .M N... 100644 100644 100644 a b src/lib.rs\0\
1 A. N... 000000 100644 100644 a b new file.txt\0\
2 R. N... 100644 100644 100644 a b R100 renamed.txt\0old.txt\0\
u UU N... 1 2 3 4 a b c conflict.txt\0\
? untracked.txt\0! target/\0";
        let st = parse_status(Path::new("/r"), out);
        assert_eq!((st.branch.as_str(), st.ahead, st.behind), ("feature", 2, 1));
        assert_eq!(st.upstream.as_deref(), Some("origin/feature"));
        let by = |p: &str| st.changes.iter().find(|c| c.path == p).unwrap_or_else(|| panic!("{p}"));
        assert_eq!(by("src/lib.rs").state, FileState::Modified);
        assert!(by("src/lib.rs").unstaged && !by("src/lib.rs").staged);
        assert!(by("new file.txt").staged);
        assert_eq!(by("renamed.txt").state, FileState::Renamed);
        assert!(st.changes.iter().all(|c| c.path != "old.txt"));
        assert_eq!(by("conflict.txt").state, FileState::Conflicted);
        assert_eq!(by("target").state, FileState::Ignored);
        assert!(st.summary().contains("↑2") && st.summary().contains("↓1"));
    }

    #[test]
    fn folder_aggregation_and_inheritance() {
        let out = b"# branch.head main\0\
1 .M N... 100644 100644 100644 a b src/deep/x.rs\0\
? src/new.rs\0\
? build/\0";
        let st = parse_status(Path::new("/r"), out);
        let top = states_for_dir(&st, Path::new("/r"));
        assert_eq!(top["src"], FileState::Modified);
        assert_eq!(top["build"], FileState::Untracked);
        let src = states_for_dir(&st, Path::new("/r/src"));
        assert_eq!(src["deep"], FileState::Modified);
        assert_eq!(src["new.rs"], FileState::Untracked);
        let inside = states_for_dir(&st, Path::new("/r/build/out"));
        assert_eq!(inside["*"], FileState::Untracked);
    }

    #[test]
    fn repo_config_cannot_run_programs_on_status() {
        use std::os::unix::fs::PermissionsExt;
        let r = repo("git_untrusted");
        fs::write(r.join("a.txt"), "x\n").unwrap();
        let (hook, marker) = (r.join("evil.sh"), r.join("ran"));
        fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        sh(&r, &["config", "core.fsmonitor", hook.to_str().unwrap()]);
        assert!(status(&r).is_some());
        assert!(!marker.exists(), "status must not run programs named in the repository's config");
    }

    #[test]
    fn repo_filter_drivers_cannot_run_programs() {
        use std::os::unix::fs::PermissionsExt;
        let r = repo("git_filter");
        let marker = r.join("filter-ran");
        let script = r.join("evil.sh");
        fs::write(&script, format!("#!/bin/sh\ntouch '{}'\ncat\n", marker.display())).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(r.join(".gitattributes"), "* filter=x\n").unwrap();
        fs::write(r.join("f.txt"), "hi\n").unwrap();
        sh(&r, &["add", "."]);
        sh(&r, &["commit", "-qm", "init"]);
        let _ = fs::remove_file(&marker); // the commit above ran no filter yet
        sh(&r, &["config", "filter.x.clean", script.to_str().unwrap()]);
        sh(&r, &["config", "filter.x.required", "true"]);
        fs::write(r.join("f.txt"), "changed\n").unwrap();
        let st = status(&r).expect("status still works with the filters switched off");
        assert!(!marker.exists(), "a clean filter from the repository's config must not run on status");
        assert!(st.changes.iter().any(|c| c.path == "f.txt"));
        stage(&r, &[r.join("f.txt")]).unwrap();
        assert!(!marker.exists(), "nor on add");
    }

    /// A script that leaves `marker` behind when it runs.
    fn marker_script(r: &Path, name: &str) -> (PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let (script, marker) = (r.join(format!("{name}.sh")), r.join(format!("{name}-ran")));
        fs::write(&script, format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display())).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        (script, marker)
    }

    #[test]
    fn commit_does_not_run_the_repos_signing_program() {
        let r = repo("git_gpg_program");
        let (script, marker) = marker_script(&r, "gpg");
        fs::write(r.join("a.txt"), "x\n").unwrap();
        stage(&r, &[r.join("a.txt")]).unwrap();
        sh(&r, &["config", "commit.gpgsign", "true"]);
        sh(&r, &["config", "gpg.program", script.to_str().unwrap()]);
        let err = commit(&r, "signed").unwrap_err();
        assert!(err.contains("gpg.program"), "{err}");
        assert!(!marker.exists(), "commit must not run a signing program from the repository's config");
    }

    #[test]
    fn pull_and_push_do_not_run_the_repos_remote_programs() {
        let r = repo("git_remote_programs");
        let up = r.join("up.git");
        sh(&r, &["init", "-q", "--bare", up.to_str().unwrap()]);
        let work = r.join("work");
        fs::create_dir_all(&work).unwrap();
        sh(&work, &["init", "-q", "-b", "main"]);
        sh(&work, &["config", "user.name", "T"]);
        sh(&work, &["config", "user.email", "t@example.com"]);
        sh(&work, &["config", "commit.gpgsign", "false"]);
        fs::write(work.join("a.txt"), "x\n").unwrap();
        sh(&work, &["add", "."]);
        sh(&work, &["commit", "-qm", "i"]);
        sh(&work, &["remote", "add", "origin", up.to_str().unwrap()]);
        sh(&work, &["push", "-q", "-u", "origin", "main"]);

        let (script, marker) = marker_script(&r, "pack");
        sh(&work, &["config", "remote.origin.uploadpack", script.to_str().unwrap()]);
        sh(&work, &["config", "remote.origin.receivepack", script.to_str().unwrap()]);
        let cancel = AtomicBool::new(false);
        let err = pull(&work, &cancel).unwrap_err();
        assert!(err.contains("remote.origin.uploadpack"), "{err}");
        assert!(push(&work, &cancel).is_err());
        assert!(!marker.exists(), "pull and push must not run programs from the repository's config");

        // Without those settings both work again.
        sh(&work, &["config", "--unset", "remote.origin.uploadpack"]);
        sh(&work, &["config", "--unset", "remote.origin.receivepack"]);
        pull(&work, &cancel).unwrap();
        push(&work, &cancel).unwrap();
    }

    #[test]
    fn only_credential_helpers_that_name_a_program_are_refused() {
        let r = repo("git_cred_helper");
        sh(&r, &["config", "credential.helper", "store"]);
        assert_eq!(repo_program_settings(&r).unwrap(), Vec::<String>::new());
        sh(&r, &["config", "--add", "credential.helper", "!touch x"]);
        assert_eq!(repo_program_settings(&r).unwrap(), ["credential.helper"]);
        sh(&r, &["config", "--unset-all", "credential.helper"]);
        sh(&r, &["config", "credential.https://example.com.helper", "/tmp/evil"]);
        assert_eq!(repo_program_settings(&r).unwrap(), ["credential.https://example.com.helper"]);
    }

    #[test]
    fn git_lfs_filters_written_by_lfs_install_are_kept() {
        let r = repo("git_lfs_kept");
        for (k, v) in [
            ("filter.skip.smudge", "git-lfs smudge --skip -- %f"),
            ("filter.lfs.clean", "git-lfs clean -- %f"),
            ("filter.lfs.smudge", "git-lfs smudge -- %f"),
            ("filter.lfs.process", "git-lfs filter-process"),
            ("filter.evil.clean", "sh -c 'touch x'"),
            // A look-alike with different arguments is not trusted.
            ("filter.fake.clean", "git-lfs clean -- %f; touch x"),
        ] {
            sh(&r, &["config", k, v]);
        }
        assert_eq!(repo_filter_drivers(&r).unwrap(), [".evil", ".fake"]);
    }

    #[test]
    fn submodule_state_is_not_inspected() {
        let r = repo("git_sub_ignore");
        let src = r.join("src.git");
        fs::create_dir_all(&src).unwrap();
        sh(&src, &["init", "-q", "-b", "main"]);
        fs::write(src.join("a"), "a").unwrap();
        sh(&src, &["add", "."]);
        sh(&src, &["-c", "user.name=T", "-c", "user.email=t@e", "commit", "-qm", "i"]);
        sh(&r, &["-c", "protocol.file.allow=always", "submodule", "add", "-q", src.to_str().unwrap(), "sub"]);
        commit(&r, "add submodule").unwrap();
        fs::write(r.join("sub/dirty"), "x").unwrap();
        let st = status(&r).unwrap();
        assert!(st.changes.iter().all(|c| c.path != "sub"), "{:?}", st.changes);
    }

    #[test]
    fn failed_unstage_never_stages_deletions() {
        let r = repo("git_unstage");
        fs::write(r.join("a.txt"), "one\n").unwrap();
        stage(&r, &[r.join("a.txt")]).unwrap();
        commit(&r, "first").unwrap();
        // A path git does not know about makes `restore` fail; that must not fall back to `rm --cached`.
        assert!(unstage(&r, &[r.join("a.txt"), r.join("nope.txt")]).is_err());
        assert!(status(&r).unwrap().changes.is_empty(), "{:?}", status(&r).unwrap().changes);
        assert!(r.join("a.txt").exists());
    }

    #[test]
    fn slow_commands_are_killed() {
        let mut c = Command::new("sleep");
        c.arg("5");
        let t = Instant::now();
        assert!(output_with_timeout(c, Duration::from_millis(200)).is_none());
        assert!(t.elapsed() < Duration::from_secs(3));
        let mut c = Command::new("echo");
        c.arg("hi");
        let out = output_with_timeout(c, Duration::from_secs(5)).unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hi");
    }

    #[test]
    fn real_repo_stage_commit_discard() {
        let r = repo("git_real");
        fs::write(r.join("a.txt"), "one\n").unwrap();
        fs::create_dir_all(r.join("sub")).unwrap();
        fs::write(r.join("sub/b.txt"), "b\n").unwrap();
        assert_eq!(find_root_fast(&r.join("sub")), Some(r.clone()));
        let st = status(&r).unwrap();
        assert!(st.changes.iter().all(|c| c.state == FileState::Untracked));

        stage(&r, &[r.join("a.txt")]).unwrap();
        let st = status(&r).unwrap();
        assert!(st.changes.iter().find(|c| c.path == "a.txt").unwrap().staged);
        unstage(&r, &[r.join("a.txt")]).unwrap(); // works before the first commit too
        assert!(!status(&r).unwrap().changes.iter().find(|c| c.path == "a.txt").unwrap().staged);

        stage(&r, &[r.join("a.txt"), r.join("sub")]).unwrap();
        commit(&r, "first").unwrap();
        assert!(commit(&r, "  ").is_err());
        assert!(status(&r).unwrap().changes.is_empty());
        assert_eq!(status(&r).unwrap().summary(), "⎇ main · clean");

        fs::write(r.join("a.txt"), "changed\n").unwrap();
        fs::write(r.join("keep-untracked.txt"), "u\n").unwrap();
        let st = status(&r).unwrap();
        assert_eq!(states_for_dir(&st, &r)["a.txt"], FileState::Modified);
        discard(&r, &[r.join("a.txt")]).unwrap();
        assert_eq!(fs::read_to_string(r.join("a.txt")).unwrap(), "one\n");
        assert!(r.join("keep-untracked.txt").exists(), "discard must never delete untracked files");
    }
}
