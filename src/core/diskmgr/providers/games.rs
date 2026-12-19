//! Game compatibility data: Proton prefixes and shader caches Steam left
//! behind for games that are no longer installed, the default Wine prefix,
//! Lutris Wine runners no game uses, and the umu runtime.
//!
//! A prefix can hold saved games, so prefixes go to the Trash. Runners,
//! runtimes and shader caches are downloaded or rebuilt, so they are deleted.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};

use crate::core::{
    diskmgr::{Action, CleanupProvider, Env, Item, Outcome, Plan, Risk, Scope, Suggestion, safety::PathPolicy},
    metadata::dir_stats,
};

fn is_dir(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// Library paths from `libraryfolders.vdf`: every `"path"  "…"` value.
pub fn parse_library_folders(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter_map(|l| {
            let mut parts = l.split('"').filter(|s| !s.trim().is_empty());
            (parts.next()? == "path").then(|| parts.next())?
        })
        .map(|p| PathBuf::from(p.replace("\\\\", "\\")))
        .filter(|p| p.is_absolute())
        .collect()
}

/// Every Steam library's `steamapps` folder, each once.
pub fn steam_libraries(env: &Env) -> Vec<PathBuf> {
    let mut roots = vec![
        env.data_dir.join("Steam"),
        env.home.join(".steam/steam"),
        env.home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ];
    let mut extra = vec![];
    for r in &roots {
        if let Ok(t) = fs::read_to_string(r.join("steamapps/libraryfolders.vdf")) {
            extra.extend(parse_library_folders(&t));
        }
    }
    roots.extend(extra);
    let mut seen = HashSet::new();
    roots
        .into_iter()
        .map(|r| r.join("steamapps"))
        .filter_map(|s| s.canonicalize().ok())
        .filter(|s| s.is_dir() && seen.insert(s.clone()))
        .collect()
}

/// App ids that have an `appmanifest_<id>.acf` in any library: installed.
fn installed_apps(libs: &[PathBuf]) -> HashSet<String> {
    libs.iter()
        .flat_map(|l| fs::read_dir(l).into_iter().flatten().flatten())
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            Some(n.strip_prefix("appmanifest_")?.strip_suffix(".acf")?.to_string())
        })
        .collect()
}

/// A Steam game's app id. Ids of non-Steam shortcuts have the top bit set and
/// never get a manifest, so they are left out; so is 0, which Steam uses itself.
fn is_steam_game_id(id: &str) -> bool {
    id.parse::<u64>().is_ok_and(|n| n > 0 && n < 1 << 31)
}

/// `<library>/steamapps/<kind>/<appid>` folders of games no library has.
fn orphans(libs: &[PathBuf], kind: &str) -> Vec<(PathBuf, String)> {
    let installed = installed_apps(libs);
    let mut v: Vec<(PathBuf, String)> = libs
        .iter()
        .flat_map(|l| fs::read_dir(l.join(kind)).into_iter().flatten().flatten())
        .filter_map(|e| {
            let id = e.file_name().to_string_lossy().into_owned();
            (is_steam_game_id(&id) && !installed.contains(&id) && is_dir(&e.path())).then(|| (e.path(), id))
        })
        .collect();
    v.sort();
    v
}

fn item(label: String, path: PathBuf, cancel: &AtomicBool, selected: bool) -> Item {
    Item { bytes: dir_stats(&path, cancel).bytes, label, path: Some(path), selected }
}

fn suggestion(id: &str, title: &str, detail: &str, items: Vec<Item>) -> Vec<Suggestion> {
    let items: Vec<Item> = items.into_iter().filter(|i| i.bytes > 0).collect();
    if items.is_empty() {
        return vec![];
    }
    vec![Suggestion {
        id: id.into(),
        title: title.into(),
        detail: detail.into(),
        est_bytes: Some(items.iter().map(|i| i.bytes).sum()),
        risk: Risk::Review,
        scope: Scope::User,
        items,
        hint: None,
        choice: false,
    }]
}

// ---- prefixes ------------------------------------------------------------------------

pub struct WinePrefixes;

impl WinePrefixes {
    fn candidates(env: &Env) -> Vec<(PathBuf, String)> {
        let mut v: Vec<(PathBuf, String)> = orphans(&steam_libraries(env), "compatdata")
            .into_iter()
            .map(|(p, id)| (p, format!("Proton prefix of uninstalled Steam game {id}")))
            .collect();
        let wine = env.home.join(".wine");
        if is_dir(&wine) && wine.join("system.reg").is_file() {
            v.push((wine, "Default Wine prefix (~/.wine)".into()));
        }
        v
    }

    fn roots(env: &Env) -> Vec<PathBuf> {
        let mut r: Vec<PathBuf> = steam_libraries(env).into_iter().map(|l| l.join("compatdata")).collect();
        r.push(env.home.clone());
        r
    }
}

impl CleanupProvider for WinePrefixes {
    fn id(&self) -> &'static str {
        "wine-prefixes"
    }

    fn available(&self, env: &Env) -> bool {
        is_dir(&env.home.join(".wine")) || !steam_libraries(env).is_empty()
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let items = Self::candidates(env).into_iter().map(|(p, l)| item(l, p, cancel, false)).collect();
        suggestion(
            "wine-prefixes",
            "Wine and Proton prefixes",
            "Windows folders made for games. Ones for uninstalled games can still hold saved games, so they go to the Trash, where you can restore them.",
            items,
        )
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        let ok = Self::candidates(env);
        let actions = selection
            .iter()
            .filter(|i| i.selected)
            .filter_map(|i| i.path.clone())
            .filter(|p| ok.iter().any(|(o, _)| o == p))
            .map(Action::TrashPath)
            .collect();
        Plan { actions }
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        super::execute(plan, env, cancel, progress, &PathPolicy::new(Self::roots(env), Duration::ZERO), false)
    }
}

// ---- runners, runtimes and shader caches ------------------------------------------------

pub struct GameRuntimes;

/// Wine versions Lutris games and runner settings ask for (`version: …`).
pub fn lutris_versions_in_use(env: &Env) -> HashSet<String> {
    let dirs = [
        env.data_dir.join("lutris/games"),
        env.home.join(".config/lutris/games"),
        env.data_dir.join("lutris/runners"),
        env.home.join(".config/lutris/runners"),
    ];
    dirs.iter()
        .flat_map(|d| fs::read_dir(d).into_iter().flatten().flatten())
        .filter(|e| e.path().extension().is_some_and(|x| x == "yml" || x == "yaml"))
        .filter_map(|e| fs::read_to_string(e.path()).ok())
        .flat_map(|t| {
            t.lines()
                .filter_map(|l| {
                    l.trim().strip_prefix("version:").map(|v| v.trim().trim_matches(['\'', '"']).to_string())
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

impl GameRuntimes {
    fn runner_dirs(env: &Env) -> Vec<PathBuf> {
        ["lutris/runners/wine", "lutris/runners/proton"]
            .iter()
            .map(|r| env.data_dir.join(r))
            .filter(|d| is_dir(d))
            .collect()
    }

    /// (path, label, pre-selected)
    fn candidates(env: &Env) -> Vec<(PathBuf, String, bool)> {
        let used = lutris_versions_in_use(env);
        let mut v = vec![];
        for dir in Self::runner_dirs(env) {
            let mut runners: Vec<PathBuf> = fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| !used.contains(&*e.file_name().to_string_lossy()) && is_dir(&e.path()))
                .map(|e| e.path())
                .collect();
            runners.sort();
            for r in runners {
                let name = r.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                v.push((r, format!("Lutris runner {name} (no game uses it)"), false));
            }
        }
        let umu = env.data_dir.join("umu");
        if is_dir(&umu) {
            v.push((umu, "umu runtime (downloaded again on the next umu launch)".into(), false));
        }
        for (p, id) in orphans(&steam_libraries(env), "shadercache") {
            v.push((p, format!("Shader cache of uninstalled Steam game {id}"), true));
        }
        v
    }

    fn roots(env: &Env) -> Vec<PathBuf> {
        let mut r = Self::runner_dirs(env);
        r.push(env.data_dir.clone());
        r.extend(steam_libraries(env).into_iter().map(|l| l.join("shadercache")));
        r
    }
}

impl CleanupProvider for GameRuntimes {
    fn id(&self) -> &'static str {
        "game-runtimes"
    }

    fn available(&self, env: &Env) -> bool {
        !Self::runner_dirs(env).is_empty() || is_dir(&env.data_dir.join("umu")) || !steam_libraries(env).is_empty()
    }

    fn scan(&self, env: &Env, cancel: &AtomicBool) -> Vec<Suggestion> {
        let items = Self::candidates(env).into_iter().map(|(p, l, s)| item(l, p, cancel, s)).collect();
        suggestion(
            "game-runtimes",
            "Game runners and caches",
            "Lutris Wine versions that no game is set to use, the umu runtime and shader caches of uninstalled Steam games. Games that use Lutris's default runner are not checked, so look before removing one.",
            items,
        )
    }

    fn plan(&self, selection: &[Item], env: &Env) -> Plan {
        let ok = Self::candidates(env);
        let actions = selection
            .iter()
            .filter(|i| i.selected)
            .filter_map(|i| i.path.clone())
            .filter(|p| ok.iter().any(|(o, _, _)| o == p))
            .map(Action::RemovePath)
            .collect();
        Plan { actions }
    }

    fn run(&self, plan: &Plan, env: &Env, cancel: &AtomicBool, progress: &dyn Fn(u64)) -> Outcome {
        super::execute(plan, env, cancel, progress, &PathPolicy::new(Self::roots(env), Duration::ZERO), false)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{test_dir, test_file};
    use super::*;
    use crate::core::diskmgr::exec::FakeRunner;

    #[test]
    fn library_folders_parse() {
        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"/home/u/.local/share/Steam\"\n\t\t\"label\"\t\t\"\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"/mnt/games/SteamLibrary\"\n\t}\n}\n";
        assert_eq!(
            parse_library_folders(vdf),
            vec![PathBuf::from("/home/u/.local/share/Steam"), PathBuf::from("/mnt/games/SteamLibrary")]
        );
    }

    fn steam(home: &Path) -> PathBuf {
        let lib = home.join(".local/share/Steam/steamapps");
        test_file(&lib.join("appmanifest_100.acf"), 10, 0);
        test_file(&lib.join("compatdata/100/pfx/user.reg"), 1000, 0); // installed
        test_file(&lib.join("compatdata/200/pfx/drive_c/save.dat"), 2000, 0); // uninstalled
        test_file(&lib.join("compatdata/3000000000/pfx/x"), 3000, 0); // non-Steam shortcut
        test_file(&lib.join("compatdata/0/pfx/x"), 3000, 0);
        test_file(&lib.join("shadercache/200/fozpipelinesv6/a"), 4000, 0);
        test_file(&lib.join("shadercache/100/fozpipelinesv6/a"), 4000, 0);
        lib
    }

    #[test]
    fn only_prefixes_of_uninstalled_steam_games_are_offered() {
        let home = test_dir("games-prefix");
        let lib = steam(&home);
        test_file(&home.join(".wine/system.reg"), 500, 0);
        let runner = FakeRunner::ok();
        let env = Env::rooted(home.clone(), &runner);
        let s = &WinePrefixes.scan(&env, &AtomicBool::new(false))[0];
        let got: Vec<_> = s.items.iter().map(|i| (i.label.as_str(), i.bytes, i.selected)).collect();
        assert_eq!(
            got,
            vec![
                ("Proton prefix of uninstalled Steam game 200", 2000, false),
                ("Default Wine prefix (~/.wine)", 500, false)
            ]
        );
        let mut items = s.items.clone();
        items.iter_mut().for_each(|i| i.selected = true);
        items.push(Item { label: "x".into(), path: Some(lib.join("compatdata/100")), bytes: 0, selected: true });
        let plan = WinePrefixes.plan(&items, &env);
        let canon = lib.canonicalize().unwrap();
        assert_eq!(
            plan.actions,
            vec![Action::TrashPath(canon.join("compatdata/200")), Action::TrashPath(home.join(".wine"))],
            "installed games are never offered, whatever the selection says"
        );
    }

    #[test]
    fn unused_runners_umu_and_orphan_shader_caches() {
        let home = test_dir("games-runtimes");
        let lib = steam(&home);
        let data = home.join(".local/share");
        test_file(&data.join("lutris/runners/wine/wine-ge-8-26/bin/wine"), 700, 0);
        test_file(&data.join("lutris/runners/wine/lutris-7.2/bin/wine"), 800, 0);
        test_file(&data.join("lutris/games/hk.yml"), 0, 0);
        fs::write(data.join("lutris/games/hk.yml"), "game:\n  exe: x\nwine:\n  version: wine-ge-8-26\n").unwrap();
        test_file(&data.join("umu/steamrt3/x"), 900, 0);
        let runner = FakeRunner::ok();
        let env = Env::rooted(home.clone(), &runner);
        let s = &GameRuntimes.scan(&env, &AtomicBool::new(false))[0];
        let got: Vec<_> = s.items.iter().map(|i| (i.label.as_str(), i.selected)).collect();
        assert_eq!(
            got,
            vec![
                ("Lutris runner lutris-7.2 (no game uses it)", false),
                ("umu runtime (downloaded again on the next umu launch)", false),
                ("Shader cache of uninstalled Steam game 200", true),
            ]
        );
        let mut items = s.items.clone();
        items.iter_mut().for_each(|i| i.selected = true);
        let plan = GameRuntimes.plan(&items, &env);
        let out = GameRuntimes.run(&plan, &env, &AtomicBool::new(false), &|_| {});
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!(out.freed, 800 + 900 + 4000);
        assert!(data.join("lutris/runners/wine/wine-ge-8-26/bin/wine").exists());
        assert!(!data.join("lutris/runners/wine/lutris-7.2").exists());
        assert!(lib.join("shadercache/100").exists() && !lib.join("shadercache/200").exists());
    }
}
