# Developing Luma

Everything for people who want to build, change or release Luma. For using it, see the [README](../README.md).

## Building from source

```sh
# Debian / Ubuntu
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev libsqlite3-dev libgstreamer1.0-dev libarchive-tools git
# Arch
sudo pacman -S base-devel gtk4 libadwaita sqlite gstreamer gst-plugins-base libarchive git
# Fedora
sudo dnf install gcc make pkgconf-pkg-config gtk4-devel libadwaita-devel sqlite-devel gstreamer1-devel bsdtar git

# Rust 1.88 or newer (edition 2024): https://rustup.rs
cargo run --release
```

Install system-wide (binary, desktop entry, AppStream metadata, icons):

```sh
make
sudo make install PREFIX=/usr          # DESTDIR is honoured for packaging
sudo make uninstall PREFIX=/usr
```

## Architecture

```text
src/
├── main.rs         `luma --portal` runs the file chooser backend instead of the app
├── application/    app lifecycle, action registry, shared state, embedded resources,
│                   portal (org.freedesktop.impl.portal.FileChooser over D-Bus)
├── core/           UI-independent logic (GIO, std only)
│   ├── filesystem/     async directory loading, icons by type, human sizes
│   ├── navigation/     history
│   ├── operations/     copy/move/trash/delete engine, rename, trash lookup, undo
│   ├── search/  duplicates/  compare/  permissions/  metadata/
│   ├── default_apps    mimeapps.list, portals.conf and D-Bus service text (pure, tested)
│   └── diskmgr/        cleanup providers, safety policy, SMART and fs-check parsers,
│                       root-action allow-list, schedule config and unit text, headless run
├── services/       archive (bsdtar), thumbnails, document (PDF pages via poppler-utils, office via LibreOffice),
│                   mounts, storage info,
│                   diskmgr (worker threads, pkexec runner), cleanup_schedule (systemd user timer),
│                   default_fm (default file manager and file chooser switches)
├── integrations/   git, network (GVfs), cloud (rclone), terminal, plugins
├── database/       SQLite schema, migrations, repository
├── settings/       preferences and their persistence
└── ui/             GTK widgets: window, pane, tabs, sidebar, views, dialogs (settings), menus,
                    chooser (the Open and Save window), recent, default_app
```

Guiding rules:

- The **UI never does expensive work**; it talks to the engine through channels and applies results on the main thread.
- **`core` does not know about widgets.** It is the part covered by tests.
- **GIO / GFile** is the filesystem abstraction (local, remote, trash, mounts). `std::fs` is used where direct local access is simpler.
- Each file operation is a worker thread that streams `Progress`, `Conflict` and `Finished` events back over an async channel and blocks on conflict answers.
- SQLite stores application metadata only; file metadata always comes from the filesystem.
- Context menus are rendered as plain popovers from a `gio::Menu` model because GTK's `PopoverMenu` caps its height and scrolls.
- Icons are compiled into the binary and unpacked on first run, so a bare binary or AppImage looks right.

## Testing and tooling

```sh
cargo test                                   # unit tests (needs git and bsdtar for a few)
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

The test suite covers the file-operation engine (conflicts, no-overwrite, merges, moves, summaries), undo and trash restore, rename planning,
search, duplicates, compare, permissions, checksums, archives (all formats round-trip), Git parsing against real repositories, plugin loading,
the database, metadata extractors and icon extraction.

Debug builds understand a few environment variables for taking screenshots: `FM_SELECT=<name>` selects an item, `FM_MENU=item|bg` opens a
context menu (`wheel` and `convert` open the convert wheel and dialog for the selection), `FM_MENU_CLICK=<label>` presses an entry in it, `FM_QUICKLOOK=1` opens Quick Look (and runs beside a normal instance), `FM_POPUP=recent|menu|win.<action>`
opens a header popover or runs a window action (`win.extensions` opens Settings on that page), `FM_CHOOSER_ACCEPT=1` presses the
Open/Save button of a chooser 1.5 s after it appears, and `FM_ACCENT=#e66100` stands in for the system accent colour. Point
`XDG_DATA_HOME` and `XDG_CONFIG_HOME` at a scratch folder to see the first-run offer without touching your own settings.

**The Open and Save dialogs** are an `xdg-desktop-portal` backend. To try one without installing anything, run the backend and call
it directly:

```sh
target/debug/luma --portal &
gdbus call --session --dest org.freedesktop.impl.portal.desktop.luma \
  --object-path /org/freedesktop/portal/desktop \
  --method org.freedesktop.impl.portal.FileChooser.OpenFile /req/1 "" "" "Open File" "{'multiple': <true>}"
```

The reply is `(0, {'uris': [...]})` for a pick and `1` for Cancel. Packages install `data/luma.portal` and the D-Bus service; the
user's portals.conf picks the backend when the setting is on. `core::default_apps` holds every file format involved and is tested.

**Icons** are generated by `tools/gen_icons.py` (needs `pip install shapely svgpathtools numpy`). GTK recolours symbolic icons by forcing a fill and
ignores strokes, so the script converts every stroke into a filled outline. The generated SVGs are committed.

**Styling** lives in `data/style.css` (rules) plus `data/theme-light.css` and `data/theme-dark.css` (colour tokens and libadwaita's named
colours). `src/application/theme.rs` loads the palette that matches libadwaita's dark state in front of the rules and swaps it when the
scheme changes. The accent is the system's: palettes derive it from libadwaita's `@accent_bg_color` and never redefine it. Rules
must only use palette names, and both palettes must define the same names; `cargo test theme` checks all of this.

**Versioning**: `tools/bump-version.sh X.Y.Z` updates `Cargo.toml`, the PKGBUILD, the RPM spec, the AppStream release list and the changelog;
`tools/check-version.sh` verifies they agree (CI runs it, and on tags also checks the tag).

## Continuous integration and releases

All workflows live in `.github/workflows/`.

### `ci.yml` – on every push and pull request

| Job | What it does |
|---|---|
| **lint** | `cargo fmt --check` and `cargo clippy -D warnings` |
| **test** | build and run the test suite on Ubuntu 24.04 |
| **distros** | build and test inside Fedora and Arch containers (newer GTK and libadwaita than Ubuntu) |
| **metadata** | validate the desktop entry and AppStream file, check version consistency, syntax-check the shell scripts |
| **audit** | `cargo audit` against the RustSec database; a new advisory fails the build |

Dependabot keeps Cargo dependencies and GitHub Actions up to date.

### `release.yml` – on a tag `v*` (or run manually for a dry run)

| Job | Runner | Output |
|---|---|---|
| `binary` | Ubuntu 24.04 (x86_64) and 24.04-arm (aarch64) | `luma-<v>-<arch>-linux.tar.gz` |
| `deb` | same | `luma_<v>-1_<amd64|arm64>.deb` via `cargo-deb` |
| `appimage` | same | `luma-<v>-<arch>.AppImage` via linuxdeploy and its GTK plug-in |
| `arch` | `archlinux` container | `luma-<v>-1-x86_64.pkg.tar.zst` via `makepkg` |
| `fedora` | `fedora` container | `luma-<v>-1.<dist>.x86_64.rpm` via `rpmbuild` |
| `release` | — | collects everything, writes `SHA256SUMS`, attests provenance, publishes the GitHub release with the changelog section as its notes |

A manual run (*Actions → Release → Run workflow*) builds every artifact and uploads them to the run, but does not publish.

### Updates (`core/update.rs`, `services/update.rs`, `ui/update.rs`)

The app updates itself from these releases, so the release files are a contract:

- Names must keep their patterns (`luma-<v>-<arch>.AppImage`, `luma-<v>-<arch>-linux.tar.gz`, `luma_<v>-*_<debarch>.deb`, `luma-<v>-*.<arch>.rpm`, `luma-<v>-*-<arch>.pkg.tar.zst`); `every_release_package_is_found` lists them.
- `SHA256SUMS` must list every file. Luma refuses a file it can't verify.
- The tarball's `install.sh --prefix DIR` must work for the prefix Luma was installed in, and replace `bin/luma` by renaming (never by writing into it).
- Notes come from the release body, or from the tag's `CHANGELOG.md` section when GitHub's API limit is used up (the check then reads `releases/latest` and `releases/expanded_assets/<tag>`).

How it installs: apt-get / dnf (zypper, rpm) / pacman through `pkexec` for packages; the AppImage is renamed over `$APPIMAGE` (`pkexec install` if its folder is root-owned); the tarball is unpacked and its `install.sh` run (through `pkexec` for a root prefix). Tools are looked up only in root-owned system folders. "Restart now" quits and `exec`s the new binary from `main`.

Build with `LUMA_UPDATER=off` to turn it off (distribution packages). Debug builds can try the whole flow without a release: `LUMA_UPDATE_FROM=0.5.0 LUMA_UPDATE_INSTALL=portable:/tmp/prefix LUMA_UPDATE_AUTO=1 cargo run` (the last one presses Update by itself). `LUMA_UPDATE_FROM=0.0.1 cargo test live_update -- --ignored` downloads the latest tarball and installs it into `target/test-tmp`.

### Cutting a release

```sh
tools/bump-version.sh 0.2.0        # edits the version everywhere, adds a changelog stub
$EDITOR CHANGELOG.md               # write the release notes
tools/check-version.sh             # must pass
git commit -am "Release 0.2.0"
git tag v0.2.0 && git push --follow-tags
```

### One-time setup

- Enable *Settings → Actions → General → Workflow permissions → Read and write*, which the release job needs.
- To publish to the AUR, copy `packaging/arch/PKGBUILD` and point `source` at the release tarball.

## Status against the specification

Implemented: the whole of phases 1–7 of the original product specification except the items below.

| Not implemented yet | Notes |
|---|---|
| GSettings | preferences are stored in SQLite instead, which works without installing a schema |
| Embedded terminal panel | an external terminal is launched; there is no UI to choose the emulator |
| Video and PDF thumbnails in the file views | existing system thumbnails are used when present; Quick Look draws PDF pages itself |
| Archive previews in Quick Look | use *Browse Contents…* |
| List columns for created date, permissions, owner and group; configurable columns; expandable folder sizes | shown in Properties instead |
| Selecting by pattern, extension or type; invert selection | |
| Column-view sort order, column widths and context menu | |
| Disk Manager: kernel and orphan removal | shown as a command to copy; Luma never runs it |
| Persistent operation history | the undo list is in memory (the `operation_history` table is not created) |
| Saved searches beyond the history of queries | |
| Desktop-environment-specific theming | the app follows libadwaita |
