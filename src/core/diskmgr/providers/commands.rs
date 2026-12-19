//! Cleanups done by a program's own command, run as the user: unused Flatpak
//! runtimes, Docker and Podman leftovers, Ollama models and old Rust
//! toolchains. Each command is fixed; the only variable part is a name the
//! program itself listed a moment before, and only names it still lists when
//! the plan is made are used.

use std::{path::PathBuf, sync::atomic::AtomicBool};

use super::root::parse_size;
use crate::core::{
    diskmgr::{
        Action, CleanupProvider, CmdSpec, Env, Item, Outcome, Plan, Risk, Scope, Suggestion, safety::PathPolicy,
    },
    metadata::dir_stats,
};

/// `tool` from the user's tools with `args`, or `None` if it is not installed.
fn user_cmd<I, S>(env: &Env, tool: &str, args: I) -> Option<CmdSpec>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let path = env.user_tools.path(tool)?;
    Some(CmdSpec::user(std::iter::once(path.to_string_lossy().into_owned()).chain(args.into_iter().map(Into::into))))
}

/// Output of a command that succeeded.
fn output(env: &Env, cmd: Option<CmdSpec>, cancel: &AtomicBool) -> Option<String> {
    let out = env.runner.run(&cmd?, cancel).ok()?;
    out.success().then_some(out.stdout)
}

/// Runs commands only: any delete in a plan is refused (no allowed folders).
fn run_commands(plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
    super::execute(plan, env, cancel, progress, &PathPolicy::new(vec![], std::time::Duration::ZERO), false)
}

fn item(label: impl Into<String>, bytes: u64) -> Item {
    Item { label: label.into(), path: None, bytes, selected: false }
}

fn suggestion(id: &str, title: String, detail: String, items: Vec<Item>) -> Vec<Suggestion> {
    if items.is_empty() {
        return vec![];
    }
    vec![Suggestion {
        id: id.into(),
        title,
        detail,
        est_bytes: Some(items.iter().map(|i| i.bytes).sum::<u64>()).filter(|b| *b > 0),
        risk: Risk::Review,
        scope: Scope::User,
        items,
        hint: None,
        choice: false,
    }]
}

/// A name a program printed that is safe to hand back to it as one argument.
fn is_safe_name(s: &str) -> bool {
    (1..=200).contains(&s.len())
        && !s.starts_with('-')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:/@+-".contains(&b))
}

// ---- Flatpak -------------------------------------------------------------------

pub struct FlatpakUnused;

const FLATPAK_LABEL: &str = "Unused runtimes and extensions";

/// The refs `flatpak uninstall --unused` lists before it asks to go ahead:
/// numbered rows of tab-separated columns: number, ID, branch, operation.
pub fn parse_flatpak_unused(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let cols: Vec<&str> = l.split('\t').map(str::trim).filter(|c| !c.is_empty()).collect();
            let num = cols.first()?.strip_suffix('.')?;
            (num.parse::<u32>().is_ok() && cols.len() >= 3).then(|| (cols[1].to_string(), cols[2].to_string()))
        })
        .collect()
}

/// `flatpak list --columns=ref,size`: size per `name/arch/branch`.
pub fn parse_flatpak_sizes(text: &str) -> Vec<(String, u64)> {
    text.lines()
        .filter_map(|l| {
            let (r, size) = l.split_once('\t')?;
            Some((r.trim().to_string(), parse_size(size.trim())?))
        })
        .collect()
}

fn flatpak_unused(env: &Env, cancel: &AtomicBool) -> Vec<(String, String)> {
    // There is no dry run: the command lists what it would remove, then asks
    // once per installation, and is told "no" each time.
    let cmd = user_cmd(env, "flatpak", ["uninstall", "--unused"]).map(|c| c.with_stdin("n\nn\nn\n"));
    let Some(cmd) = cmd else { return vec![] };
    env.runner.run(&cmd, cancel).map(|o| parse_flatpak_unused(&o.stdout)).unwrap_or_default()
}

impl CleanupProvider for FlatpakUnused {
    fn id(&self) -> &'static str {
        "flatpak-unused"
    }

    fn available(&self, env: &Env) -> bool {
        env.user_tools.has("flatpak")
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let unused = flatpak_unused(env, cancel);
        if unused.is_empty() {
            return vec![];
        }
        let sizes = output(env, user_cmd(env, "flatpak", ["list", "--columns=ref,size"]), cancel)
            .map(|t| parse_flatpak_sizes(&t))
            .unwrap_or_default();
        let bytes: u64 = unused
            .iter()
            .filter_map(|(name, branch)| {
                sizes.iter().find(|(r, _)| r.starts_with(&format!("{name}/")) && r.ends_with(&format!("/{branch}")))
            })
            .map(|(_, b)| *b)
            .sum();
        let names: Vec<String> = unused.iter().map(|(n, b)| format!("{n} {b}")).collect();
        let preview = names.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
        let more = if names.len() > 6 { format!(" and {} more", names.len() - 6) } else { String::new() };
        let mut it = item(FLATPAK_LABEL, bytes);
        it.selected = true;
        suggestion(
            "flatpak-unused",
            "Unused Flatpak runtimes".into(),
            format!(
                "Runtimes no installed app needs any more: {preview}{more}. Removing system-wide ones may ask for your password."
            ),
            vec![it],
        )
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        if !selection.iter().any(|i| i.selected && i.label == FLATPAK_LABEL) {
            return Plan::default();
        }
        let cmd = user_cmd(env, "flatpak", ["uninstall", "--unused", "-y", "--noninteractive"]);
        Plan { actions: cmd.map(Action::Exec).into_iter().collect() }
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        run_commands(plan, env, cancel, progress)
    }
}

// ---- Docker and Podman -----------------------------------------------------------

pub struct Containers {
    pub tool: &'static str,
}

const C_SYSTEM: &str = "Stopped containers, unused images and build cache";
const C_VOLUMES: &str = "Unused volumes (data containers stored)";

/// "12.35GB", "151.6kB", "0B", "1.2 GB (50%)".
pub fn parse_container_size(text: &str) -> Option<u64> {
    let t = text.split('(').next()?.trim();
    let split = t.find(|c: char| c.is_ascii_alphabetic())?;
    let (n, unit) = t.split_at(split);
    parse_size(&format!("{} {}", n.trim(), unit.trim()))
}

/// `docker system df --format '{{json .}}'`: reclaimable bytes for images,
/// containers and build cache together, and for volumes.
pub fn parse_container_df(text: &str) -> Option<(u64, u64)> {
    let mut found = false;
    let (mut system, mut volumes) = (0, 0);
    for line in text.lines().filter(|l| l.trim_start().starts_with('{')) {
        let v: serde_json::Value = serde_json::from_str(line).ok()?;
        let kind = v.get("Type")?.as_str()?;
        let bytes = parse_container_size(v.get("Reclaimable")?.as_str()?).unwrap_or(0);
        found = true;
        if kind.to_ascii_lowercase().contains("volume") {
            volumes += bytes;
        } else {
            system += bytes;
        }
    }
    found.then_some((system, volumes))
}

impl Containers {
    fn name(&self) -> &'static str {
        if self.tool == "docker" { "Docker" } else { "Podman" }
    }

    /// The command for each option. `volume prune` only removes unnamed
    /// volumes on Docker 23 and later unless given `-a`, which older Docker
    /// and Podman do not know (they remove every unused volume without it).
    fn options(&self, env: &Env) -> [(&'static str, Vec<&'static str>); 2] {
        let mut volumes = vec!["volume", "prune", "-f"];
        if self.tool == "docker" && docker_api(env).is_some_and(|v| v >= (1, 42)) {
            volumes.insert(2, "-a");
        }
        [(C_SYSTEM, vec!["system", "prune", "-a", "-f"]), (C_VOLUMES, volumes)]
    }
}

/// "1.47" as (1, 47).
pub fn parse_api_version(text: &str) -> Option<(u32, u32)> {
    let (a, b) = text.trim().split_once('.')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// The Docker daemon's API version.
fn docker_api(env: &Env) -> Option<(u32, u32)> {
    let cmd = user_cmd(env, "docker", ["version", "--format", "{{.Server.APIVersion}}"]);
    output(env, cmd, &AtomicBool::new(false)).and_then(|t| parse_api_version(&t))
}

impl CleanupProvider for Containers {
    fn id(&self) -> &'static str {
        if self.tool == "docker" { "docker" } else { "podman" }
    }

    fn available(&self, env: &Env) -> bool {
        env.user_tools.has(self.tool)
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let Some(cmd) = user_cmd(env, self.tool, ["system", "df", "--format", "{{json .}}"]) else { return vec![] };
        let Ok(out) = env.runner.run(&cmd, cancel) else { return vec![] };
        if !out.success() {
            // Not in the docker group: show the command rather than fail quietly.
            if out.stderr.contains("permission denied") {
                return vec![Suggestion {
                    id: self.id().into(),
                    title: format!("{} leftovers", self.name()),
                    detail: format!(
                        "Your account cannot talk to {} directly, so Luma cannot measure or clean it.",
                        self.name()
                    ),
                    est_bytes: None,
                    risk: Risk::SuggestOnly,
                    scope: Scope::User,
                    items: vec![],
                    hint: Some(["sudo", self.tool, "system", "prune", "-a"].map(String::from).to_vec()),
                    choice: false,
                }];
            }
            return vec![];
        }
        let Some((system, volumes)) = parse_container_df(&out.stdout) else { return vec![] };
        let mut items = vec![];
        if system > 0 {
            items.push(item(C_SYSTEM, system));
        }
        if volumes > 0 {
            items.push(item(C_VOLUMES, volumes));
        }
        suggestion(
            self.id(),
            format!("{} leftovers", self.name()),
            "Images no container uses, stopped containers and build cache. Running containers and the images they use stay. Volumes can hold data, so check before removing them.".into(),
            items,
        )
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        if !selection.iter().any(|i| i.selected) {
            return Plan::default();
        }
        let actions = self
            .options(env)
            .into_iter()
            .filter(|(label, _)| selection.iter().any(|i| i.selected && i.label == *label))
            .filter_map(|(_, args)| user_cmd(env, self.tool, args))
            .map(Action::Exec)
            .collect();
        Plan { actions }
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        run_commands(plan, env, cancel, progress)
    }
}

// ---- Ollama -----------------------------------------------------------------------

pub struct OllamaModels;

/// `ollama list`: name and size of each model.
pub fn parse_ollama_list(text: &str) -> Vec<(String, u64)> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let cols: Vec<&str> = l.split_whitespace().collect();
            let name = *cols.first()?;
            let size = parse_size(&format!("{} {}", cols.get(2)?, cols.get(3)?)).unwrap_or(0);
            is_safe_name(name).then(|| (name.to_string(), size))
        })
        .collect()
}

fn ollama_models(env: &Env, cancel: &AtomicBool) -> Vec<(String, u64)> {
    output(env, user_cmd(env, "ollama", ["list"]), cancel).map(|t| parse_ollama_list(&t)).unwrap_or_default()
}

impl CleanupProvider for OllamaModels {
    fn id(&self) -> &'static str {
        "ollama"
    }

    fn available(&self, env: &Env) -> bool {
        env.user_tools.has("ollama")
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let items = ollama_models(env, cancel).into_iter().map(|(n, b)| item(n, b)).collect();
        suggestion(
            "ollama",
            "Ollama models".into(),
            "Downloaded language models. Tick the ones you no longer use; they can be pulled again later.".into(),
            items,
        )
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        let actions = ollama_models(env, &AtomicBool::new(false))
            .into_iter()
            .filter(|(n, _)| selection.iter().any(|i| i.selected && &i.label == n))
            .filter_map(|(n, _)| user_cmd(env, "ollama", ["rm".to_string(), n]))
            .map(Action::Exec)
            .collect();
        Plan { actions }
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        run_commands(plan, env, cancel, progress)
    }
}

// ---- rustup toolchains -------------------------------------------------------------

pub struct RustToolchains;

/// `rustup toolchain list`: toolchains that are neither the default nor
/// active (in use by an override or the current folder).
pub fn parse_rustup_unused(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let (name, notes) = l.split_once(' ').unwrap_or((l, ""));
            let name = name.trim();
            let busy = ["default", "active", "override"].iter().any(|k| notes.contains(k));
            (!busy && is_safe_name(name) && !name.contains('/')).then(|| name.to_string())
        })
        .collect()
}

fn rustup_unused(env: &Env, cancel: &AtomicBool) -> Vec<String> {
    output(env, user_cmd(env, "rustup", ["toolchain", "list"]), cancel)
        .map(|t| parse_rustup_unused(&t))
        .unwrap_or_default()
}

fn rustup_home(env: &Env) -> PathBuf {
    #[cfg(not(test))]
    if let Some(p) = std::env::var_os("RUSTUP_HOME").map(PathBuf::from).filter(|p| p.is_absolute()) {
        return p;
    }
    env.home.join(".rustup")
}

impl CleanupProvider for RustToolchains {
    fn id(&self) -> &'static str {
        "rust-toolchains"
    }

    fn available(&self, env: &Env) -> bool {
        env.user_tools.has("rustup")
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let dir = rustup_home(env).join("toolchains");
        let items = rustup_unused(env, cancel)
            .into_iter()
            .map(|n| {
                let bytes = dir_stats(&dir.join(&n), cancel).bytes;
                item(n, bytes)
            })
            .collect();
        suggestion(
            "rust-toolchains",
            "Old Rust toolchains".into(),
            "Toolchains that are not your default. A project pinned to one installs it again when built.".into(),
            items,
        )
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        let actions = rustup_unused(env, &AtomicBool::new(false))
            .into_iter()
            .filter(|n| selection.iter().any(|i| i.selected && &i.label == n))
            .filter_map(|n| user_cmd(env, "rustup", ["toolchain".to_string(), "uninstall".into(), n]))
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
        exec::{CmdOutput, FakeRunner},
    };
    use std::{fs, os::unix::fs::PermissionsExt};

    fn tools(home: &std::path::Path, progs: &[&str]) -> ToolSet {
        let d = home.join("bin");
        fs::create_dir_all(&d).unwrap();
        for p in progs {
            fs::write(d.join(p), "#!/bin/sh\n").unwrap();
            fs::set_permissions(d.join(p), fs::Permissions::from_mode(0o755)).unwrap();
        }
        ToolSet::detect_in(&[d], crate::core::diskmgr::tools::USER_KNOWN)
    }

    fn runner(f: impl Fn(&[String]) -> (i32, &'static str, &'static str) + Send + Sync + 'static) -> FakeRunner {
        FakeRunner {
            calls: Default::default(),
            reply: Box::new(move |c| {
                assert!(!c.privileged, "these run as the user");
                let (code, out, err) = f(&c.argv[1..]);
                Ok(CmdOutput { code: Some(code), stdout: out.into(), stderr: err.into() })
            }),
        }
    }

    fn tick(items: &[Item], label: &str) -> Vec<Item> {
        items
            .iter()
            .cloned()
            .map(|mut i| {
                i.selected = i.label == label;
                i
            })
            .collect()
    }

    fn exec_args(plan: &Plan) -> Vec<Vec<String>> {
        plan.actions
            .iter()
            .map(|a| match a {
                Action::Exec(c) => {
                    assert!(!c.privileged && c.argv[0].starts_with('/'));
                    c.argv[1..].to_vec()
                }
                other => panic!("unexpected {other:?}"),
            })
            .collect()
    }

    const FLATPAK_PROMPT: &str = "\n\tID\tBranch\tOp\n 1.\t   \tcom.stremio.Stremio.Locale\tstable\tr\n 2.\t   \torg.freedesktop.Platform\t25.08\tr\n\nProceed with these changes to the system installation? [Y/n]: n\n";

    #[test]
    fn flatpak_lists_without_removing_then_removes_on_request() {
        assert_eq!(
            parse_flatpak_unused(FLATPAK_PROMPT),
            vec![
                ("com.stremio.Stremio.Locale".to_string(), "stable".to_string()),
                ("org.freedesktop.Platform".to_string(), "25.08".to_string())
            ]
        );
        let home = test_dir("cmd-flatpak");
        let r = runner(|a| match a[0].as_str() {
            "uninstall" => {
                assert_eq!(a, ["uninstall", "--unused"], "the scan must never pass -y");
                (0, FLATPAK_PROMPT, "")
            }
            "list" => {
                (0, "org.freedesktop.Platform/x86_64/25.08\t671.2 MB\norg.gnome.Platform/x86_64/50\t1.1 GB\n", "")
            }
            _ => panic!("{a:?}"),
        });
        let mut e = Env::rooted(home.clone(), &r);
        e.user_tools = tools(&home, &["flatpak"]);
        let s = &FlatpakUnused.scan(&e, &AtomicBool::new(false))[0];
        assert_eq!(s.est_bytes, Some(671_200_000));
        assert!(s.detail.contains("org.freedesktop.Platform 25.08"));
        assert_eq!(r.calls()[0].stdin.as_deref(), Some("n\nn\nn\n"), "answers no to every prompt");
        let plan = FlatpakUnused.plan(&s.items, &e);
        assert_eq!(exec_args(&plan), vec![vec!["uninstall", "--unused", "-y", "--noninteractive"]]);
        assert!(FlatpakUnused.plan(&tick(&s.items, "none"), &e).actions.is_empty());
    }

    #[test]
    fn container_df_parsing() {
        assert_eq!(parse_container_size("12.35GB (82%)"), Some(12_350_000_000));
        assert_eq!(parse_container_size("151.6kB"), Some(151_600));
        assert_eq!(parse_container_size("0B (0%)"), Some(0));
        assert_eq!(parse_container_size("junk"), None);
        let df = r#"{"Active":"5","Reclaimable":"12.35GB (82%)","Size":"15.04GB","TotalCount":"22","Type":"Images"}
{"Active":"4","Reclaimable":"0B (0%)","Size":"151.6kB","TotalCount":"5","Type":"Containers"}
{"Active":"2","Reclaimable":"1.229GB (71%)","Size":"1.718GB","TotalCount":"6","Type":"Local Volumes"}
{"Active":"0","Reclaimable":"1kB","Size":"0B","TotalCount":"0","Type":"Build Cache"}"#;
        assert_eq!(parse_container_df(df), Some((12_350_001_000, 1_229_000_000)));
        assert_eq!(parse_container_df("Cannot connect to the Docker daemon"), None);
    }

    #[test]
    fn docker_offers_system_and_volumes_separately() {
        let home = test_dir("cmd-docker");
        let r = runner(|a| match a[0].as_str() {
            "version" => (0, "1.47\n", ""),
            "system" if a[1] == "df" => (
                0,
                "{\"Reclaimable\":\"2GB (50%)\",\"Type\":\"Images\"}\n{\"Reclaimable\":\"1GB\",\"Type\":\"Local Volumes\"}\n",
                "",
            ),
            _ => panic!("{a:?}"),
        });
        let mut e = Env::rooted(home.clone(), &r);
        e.user_tools = tools(&home, &["docker"]);
        let d = Containers { tool: "docker" };
        let s = &d.scan(&e, &AtomicBool::new(false))[0];
        let got: Vec<_> = s.items.iter().map(|i| (i.label.as_str(), i.bytes, i.selected)).collect();
        assert_eq!(got, vec![(C_SYSTEM, 2_000_000_000, false), (C_VOLUMES, 1_000_000_000, false)]);
        assert_eq!(exec_args(&d.plan(&tick(&s.items, C_SYSTEM), &e)), vec![vec!["system", "prune", "-a", "-f"]]);
        assert_eq!(exec_args(&d.plan(&tick(&s.items, C_VOLUMES), &e)), vec![vec!["volume", "prune", "-a", "-f"]]);
        // Podman and old Docker remove every unused volume without -a and reject it.
        let podman = Containers { tool: "podman" };
        let mut e2 = Env::rooted(home.clone(), &r);
        e2.user_tools = tools(&home, &["docker", "podman"]);
        assert_eq!(exec_args(&podman.plan(&tick(&s.items, C_VOLUMES), &e2)), vec![vec!["volume", "prune", "-f"]]);
        let old = runner(|a| match a[0].as_str() {
            "version" => (0, "1.41\n", ""),
            _ => panic!("{a:?}"),
        });
        let e3 = Env { runner: &old, ..e2 };
        assert_eq!(exec_args(&d.plan(&tick(&s.items, C_VOLUMES), &e3)), vec![vec!["volume", "prune", "-f"]]);
        assert_eq!(parse_api_version("1.47"), Some((1, 47)));
        assert_eq!(parse_api_version("garbage"), None);
    }

    #[test]
    fn docker_without_access_offers_a_command() {
        let home = test_dir("cmd-docker-denied");
        let r = runner(|_| (1, "", "permission denied while trying to connect to the Docker daemon socket"));
        let mut e = Env::rooted(home.clone(), &r);
        e.user_tools = tools(&home, &["docker"]);
        let s = &Containers { tool: "docker" }.scan(&e, &AtomicBool::new(false))[0];
        assert_eq!(s.risk, Risk::SuggestOnly);
        let r = runner(|_| (1, "", "Cannot connect to the Docker daemon. Is the docker daemon running?"));
        let e = Env { runner: &r, ..e };
        assert!(Containers { tool: "docker" }.scan(&e, &AtomicBool::new(false)).is_empty(), "daemon off: nothing");
    }

    #[test]
    fn ollama_removes_only_models_it_still_lists() {
        let list = "NAME                               ID              SIZE      MODIFIED\nqwen2.5:7b                         845dbda0ea48    4.7 GB    2 months ago\nmaternion/spark:4b    c01501909959    2.6 GB    2 months ago\n-evil  x  1 GB  now\n";
        let parsed = parse_ollama_list(list);
        assert_eq!(
            parsed,
            vec![("qwen2.5:7b".to_string(), 4_700_000_000), ("maternion/spark:4b".to_string(), 2_600_000_000)]
        );
        let home = test_dir("cmd-ollama");
        let r = runner(move |a| match a[0].as_str() {
            "list" => (0, list, ""),
            _ => panic!("{a:?}"),
        });
        let mut e = Env::rooted(home.clone(), &r);
        e.user_tools = tools(&home, &["ollama"]);
        let s = &OllamaModels.scan(&e, &AtomicBool::new(false))[0];
        assert!(s.items.iter().all(|i| !i.selected));
        let mut items = tick(&s.items, "qwen2.5:7b");
        items.push(Item { label: "--help".into(), path: None, bytes: 0, selected: true });
        items.push(Item { label: "gone:1b".into(), path: None, bytes: 0, selected: true });
        assert_eq!(exec_args(&OllamaModels.plan(&items, &e)), vec![vec!["rm", "qwen2.5:7b"]]);
    }

    #[test]
    fn rustup_keeps_default_and_active_toolchains() {
        let list = "stable-x86_64-unknown-linux-gnu (active, default)\nnightly-2024-01-01-x86_64-unknown-linux-gnu\n1.70-x86_64-unknown-linux-gnu (override)\nbeta-x86_64-unknown-linux-gnu\n";
        assert_eq!(
            parse_rustup_unused(list),
            vec!["nightly-2024-01-01-x86_64-unknown-linux-gnu", "beta-x86_64-unknown-linux-gnu"]
        );
        let home = test_dir("cmd-rustup");
        let tc = home.join(".rustup/toolchains/beta-x86_64-unknown-linux-gnu");
        fs::create_dir_all(&tc).unwrap();
        fs::write(tc.join("rustc"), vec![0u8; 5000]).unwrap();
        let r = runner(move |a| match a {
            [t, l] if t == "toolchain" && l == "list" => (0, list, ""),
            _ => panic!("{a:?}"),
        });
        let mut e = Env::rooted(home.clone(), &r);
        e.user_tools = tools(&home, &["rustup"]);
        let s = &RustToolchains.scan(&e, &AtomicBool::new(false))[0];
        assert_eq!(s.items[1].bytes, 5000);
        let plan = RustToolchains.plan(&tick(&s.items, "beta-x86_64-unknown-linux-gnu"), &e);
        assert_eq!(exec_args(&plan), vec![vec!["toolchain", "uninstall", "beta-x86_64-unknown-linux-gnu"]]);
    }

    #[test]
    fn missing_tools_mean_no_suggestions_and_no_commands() {
        let home = test_dir("cmd-none");
        let r = FakeRunner::ok();
        let e = Env::rooted(home, &r);
        for p in [
            &FlatpakUnused as &dyn CleanupProvider,
            &Containers { tool: "docker" },
            &Containers { tool: "podman" },
            &OllamaModels,
            &RustToolchains,
        ] {
            assert!(!p.available(&e));
            assert!(p.scan(&e, &AtomicBool::new(false)).is_empty());
            let all = vec![Item { label: C_SYSTEM.into(), path: None, bytes: 0, selected: true }];
            assert!(p.plan(&all, &e).actions.is_empty());
        }
        assert!(r.calls().is_empty());
    }
}
