<p align="center">
  <img src="data/icons/hicolor/scalable/apps/dev.ridom.Luma.svg" width="96" alt="Luma icon">
</p>

<h1 align="center">Luma</h1>

<p align="center">
  <b>A fast, native file manager for Linux that stays calm and out of your way.</b><br>
  Written in Rust on GTK4 and libadwaita. Finder's polish, Dolphin's power.
</p>

<p align="center">
  <a href="../../releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/shahriar-ridom/luma?label=release&color=4c7dff"></a>
  <a href="LICENSE"><img alt="License: GPL-3.0" src="https://img.shields.io/badge/license-GPL--3.0-4c7dff"></a>
  <img alt="Rust, GTK4 and libadwaita" src="https://img.shields.io/badge/Rust%20%C2%B7%20GTK4%20%C2%B7%20libadwaita-1f2430">
</p>

<p align="center">
  <a href="../../releases/latest"><b>Download</b></a> ·
  <a href="#install">Install</a> ·
  <a href="#features">Features</a> ·
  <a href="#keyboard-shortcuts">Shortcuts</a> ·
  <a href="#questions-and-fixes">Help</a>
</p>

https://github.com/user-attachments/assets/6cade9f0-9b48-4df9-b80e-4f7565c16dab

## Why Luma

- **Quick.** Folders open at once, thumbnails load in the background, and big copies never freeze the window.
- **Quiet.** A glass sidebar, tabs as chips, light and dark themes that follow your system accent, and your own icon pack or Luma's.
- **Complete.** Quick Look, a convert wheel, batch rename, duplicates, file compare, Git, tags, Disk Manager, Google Drive and network shares are built in. No extensions to hunt for.
- **Careful.** Nothing is overwritten without asking. `Ctrl+Z` undoes renames, moves, copies, conversions and Trash deletes. Commands never go through a shell, and anything that needs your password shows the exact command first.
- **Yours by default.** One switch makes Luma your system file manager and the Open/Save dialog for every app.

## Screenshots

<p align="center">
  <img src="docs/screenshots/list.png" width="820" alt="Luma in dark mode: list view, glass sidebar, tab chips, Git badges and the activity island">
</p>

| Light mode | Icon view |
|---|---|
| ![Luma in light mode](docs/screenshots/light.png) | ![Icon view with image thumbnails](docs/screenshots/grid.png) |

| Gallery view | Quick Look (`Space`) |
|---|---|
| ![Gallery view with a large preview and filmstrip](docs/screenshots/gallery.png) | ![Bezel-less Quick Look preview](docs/screenshots/quick-look.png) |

| Context menu | Convert wheel (`Ctrl+Shift+Space`) |
|---|---|
| ![Right-click menu](docs/screenshots/context-menu.png) | ![Radial convert wheel around the pointer](docs/screenshots/convert-wheel.png) |

<p align="center">
  <img src="docs/screenshots/settings.png" width="760" alt="Luma's Settings window">
</p>

## Install

Paste this into a terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/shahriar-ridom/luma/main/install.sh | sh
```

The script picks the right package for your system, checks it against the release's `SHA256SUMS` and installs it. You can [read it first](install.sh).

- **Ubuntu, Debian, Fedora, Arch** and their relatives get the native package and ask for your password once.
- **openSUSE and others** get the portable tarball in `~/.local`.
- **Older GTK** (Ubuntu 22.04, for example) gets the AppImage.
- **Alpine, Void musl, or a CPU other than x86_64 and ARM64:** Luma is built from source. The script asks before installing build tools and borrows a temporary Rust toolchain if yours is missing or too old.

Run the same command again to update. Options go after `sh -s --`, for example `... | sh -s -- --appimage`. Also available: `--tarball`, `--source`, `--yes`, `--version 0.10.0` and `--dry-run`.

### Or download a package

Grab the file for your system from the **[latest release](../../releases/latest)**:

| Distribution | File | Install with |
|---|---|---|
| Ubuntu, Debian, Mint, Pop!_OS | `luma_<version>_amd64.deb` | `sudo apt install ./luma_*_amd64.deb` |
| Arch, CachyOS, Manjaro, EndeavourOS | `luma-<version>-1-x86_64.pkg.tar.zst` | `sudo pacman -U luma-*.pkg.tar.zst` |
| Fedora | `luma-<version>-1.<fedora>.x86_64.rpm` | `sudo dnf install ./luma-*.rpm` |
| Any distribution | `luma-<version>-x86_64.AppImage` | `chmod +x luma-*.AppImage`, then run it |
| Portable | `luma-<version>-x86_64-linux.tar.gz` | Extract, then run `./install.sh` |

ARM64 builds are there too, for the Raspberry Pi 5, Apple-silicon Linux and other ARM machines.

**Needs** GTK 4.12+ and libadwaita 1.5+: Ubuntu 24.04+, Debian 13+, Fedora 40+, or any current rolling distribution. Packages pull in what they need; the AppImage brings its own libraries.

<details>
<summary><b>Optional extras</b>: install these to switch on more features</summary>

| Package | Gives you |
|---|---|
| `git` | Git badges, branch summary and Git actions in repositories |
| `gvfs`, `gvfs-fuse` | Network shares (SFTP, SMB, FTP, WebDAV) and locked drives |
| `rclone`, `fuse3` | Google Drive as a local folder |
| `poppler-utils` | PDF pages in Quick Look, PDF details, PDF to image |
| `libreoffice` | Preview and convert Word, Excel, PowerPoint, OpenDocument and RTF (in a locked-down, macro-free profile) |
| `ffmpeg` | Video length and resolution, video and audio conversion |
| `imagemagick` | Image conversion and resizing |
| `gst-plugins-good`, `gst-libav` | Audio and video playback in Quick Look and Gallery |
| `udisks2` | Mounting drives from the sidebar |
| `smartmontools`, `polkit` | Drive health and administrator cleanups in Disk Manager |
| `btrfs-progs`, `xfsprogs` | Btrfs scrubs and read-only XFS checks |
| `pacman-contrib` | Keeping two versions of each package when cleaning pacman's cache |
| `kdeconnect`, `blueman`, `localsend` | Sending files to phones and nearby devices from **Share** |

```sh
# Ubuntu / Debian
sudo apt install git gvfs gvfs-fuse rclone fuse3 poppler-utils ffmpeg imagemagick smartmontools pkexec udisks2

# Arch
sudo pacman -S git gvfs rclone fuse3 poppler ffmpeg imagemagick gst-plugins-good smartmontools polkit udisks2 pacman-contrib

# Fedora
sudo dnf install git gvfs gvfs-fuse rclone fuse3 poppler-utils ImageMagick smartmontools polkit udisks2
```
</details>

<details>
<summary><b>Check your download</b> (optional)</summary>

Every release has `SHA256SUMS` and signed build provenance:

```sh
sha256sum -c SHA256SUMS --ignore-missing
gh attestation verify <file> --repo shahriar-ridom/luma
```
</details>

### Updates

Once a day Luma looks for a new release. When there is one, it shows what's new with **Update**, **Skip this version** and **Later**. Update downloads the file built for your installation, checks it against `SHA256SUMS`, installs it through `apt`, `dnf` or `pacman` (asking for your password), or replaces the AppImage or tarball in place, then reopens your tabs after a restart.

Check by hand from **Main Menu → Check for Updates…**, or turn the daily check off in **Settings → General → Updates**. Packagers can build with `LUMA_UPDATER=off`.

## Features

### Browsing

- **Four views.** Icons (`Ctrl+1`) with live zoom, List (`Ctrl+2`) with columns that fit narrow windows, Columns (`Ctrl+3`) for Finder-style browsing, and Gallery (`Ctrl+4`) with a large preview and a filmstrip.
- **Tabs and Split View.** Tabs come back between sessions; `Ctrl+Shift+T` reopens a closed one. `F3` splits the window in two.
- **Sidebar.** Home and your folders, **Favorites** (`Ctrl+D` to pin, drag to reorder), **Trash**, **Devices**, **Network**, **Google Drive** and **Tags**. `F9` hides it, and it folds away on narrow windows.
- **Devices.** Every drive with files of its own, mounted or not, named by its label. Click one that isn't mounted to mount and open it.
- **Location bar.** Click a part of the path to jump there, or click the current folder, the empty space beside it, or press `Ctrl+L` to type, with folders suggested as you go (`~`, `~/…`, `file://` and relative paths work). Back and forward with `Alt+←` / `Alt+→` or the mouse's side buttons.
- **Filter and Recent.** `Ctrl+F` filters the folder as you type. **Recent** lists folders and files by Today, Yesterday, This week and Earlier.

### Activity island

A pill in the middle of the title bar that shows what matters now:

- The folder's size, or the drive's free space with a usage ring.
- How many items are selected, and their size.
- Click it for a storage bar (**Disk Usage…**) or the selection's details (**Properties**).
- Copies, moves, archives and conversions in progress, with speed, time left, **Pause**, **Cancel** and **Retry**.

### Quick Look (`Space`)

Select a file and press `Space`. Arrow keys step through files, `Enter` opens, `Space` or `Esc` closes.

- **Images** fill the window over a soft blur of themselves.
- **Video** plays edge to edge at its own shape. `F` or a double-click for full screen.
- **Audio** gets a small player with cover art, tags, a seek bar and ±10 s skips.
- **PDFs** scroll page by page (up to 300 pages) and say when they're locked.
- **Office files** (Word, Excel, PowerPoint, OpenDocument, RTF) show as pages through a macro-free LibreOffice profile.
- **Archives** (ZIP, TAR, 7z, RAR, ISO and more) show their contents as a tree, without extracting.
- **Anything else** keeps its details, with a note saying why there's no preview and what would fix it.

### Convert and resize (`Ctrl+Shift+Space`)

- **Convert wheel.** Select files, press `Ctrl+Shift+Space`, and the formats appear around the pointer. `1`–`8` pick one; **Customize** sits in the middle.
- **Formats.** Images through ImageMagick (PNG, JPEG, WebP, AVIF, GIF, TIFF, BMP, ICO, PDF). Video and audio through FFmpeg (MP4, WebM, MKV, MOV, GIF, MP3, M4A, OGG, Opus, FLAC, WAV). PDF pages to images. Office documents through LibreOffice.
- **Options.** Scale, fit or crop, quality, frame rate, no sound, no metadata, a destination folder, or a file size limit that finds the best quality that fits.
- Results never replace a file, show progress in the activity island and can be undone.

### Files, Trash and archives

- **Safe operations.** Copy, move, rename, batch rename and delete run in the background. Conflicts ask you. A move to another drive deletes the original only after the copy has fully worked.
- **Undo** (`Ctrl+Z`) for renames, moves, copies, conversions and Trash deletes.
- **One Trash** for your home and every mounted drive, with where each item came from and when.
- **Archives.** Create, extract (`Enter`, **Extract Here**, **Extract To…**), look inside without extracting, and open password-protected ones.

### Search, compare and properties

- **Search** (`Ctrl+Shift+F`) by name, text inside, type, size and date, with past searches kept.
- **Duplicates.** Find identical files and send extras to the Trash. One copy always stays.
- **Compare** two files side by side.
- **Properties** (`Alt+Enter`) with camera EXIF, audio tags, PDF and media details, checksums and permissions.

### Tags and Git

- **Tags** (`Alt+T`) group files across folders; filter by them from the sidebar.
- **Git.** Status badges on files, branch and ahead/behind in the status bar, and **Stage**, **Unstage**, **Discard**, **Commit**, **Pull** and **Push** from the right-click menu. Untrusted repository hooks (`core.fsmonitor`, `core.hooksPath`, `protocol.ext`) are switched off while Luma looks.

### Cloud, network and sharing

- **Google Drive** mounted as a folder through `rclone`.
- **Network** (`Ctrl+K`): SFTP, SMB, FTP and WebDAV through GVfs. Passwords are never saved or shown.
- **Share.** Right-click files → **Share** to send them to a phone over Luma Drop (folders too), KDE Connect, Zorin Connect or GSConnect, over Bluetooth, with LocalSend, to Telegram or by email. Only what's installed is listed.

### Disk Manager

Open it from **Main Menu → Disk Manager…**, **Disk Usage…** in the activity island, or by right-clicking a drive.

- **Drives.** Every mounted drive with used and free space. Open or eject.
- **Usage.** Folder sizes as bars. Click a folder to go into it.
- **Cleanup.** Finds space you can get back, sorted into five groups:
  - *System and packages:* Trash, the package cache, pacman's leftover downloads, unused packages, Flatpak runtimes, old snap revisions, the journal, crash dumps, your old files in `/tmp`.
  - *Developer tools:* caches of npm, pnpm, Yarn, Bun, pip, uv, Poetry, Conda, Cargo, Go, Deno, Gradle, Maven, ccache, Playwright and more, plus old Rust toolchains.
  - *Browsers and apps:* Chrome, Chromium, Brave, Firefox, LibreWolf, Zen, Vivaldi, Edge, Opera and Electron app caches.
  - *Containers, VMs and AI:* Docker and Podman leftovers, Ollama models, Hugging Face and PyTorch downloads, Python virtual environments.
  - *Desktop, games and files:* shader caches, thumbnails, old installers in Downloads, config backups, Proton prefixes of uninstalled games, unused Wine and Lutris runners.
  - Tick **Also search all my folders** to find large files, duplicates and the `node_modules`, `target` and `.venv` folders of projects you've left alone.

  You see exactly what goes before anything does. Things that may hold your own files, like installers, backups and game prefixes, go to the Trash. A cache whose program is running isn't ticked, and the summary tells you how much space came back.
- **Health.** SMART data for SATA and NVMe drives, short self-tests, read-only checks for ext4, vfat and XFS, and Btrfs scrubs.
- **Schedule.** Optional cleanup on a systemd user timer (`luma --cleanup-run`, or `--dry-run` to see what it would do).

Administrator steps come from a fixed list, run through `pkexec`, and always show the exact command first.

### Desktop integration

- **Default file manager.** **Settings → General → Default file manager** makes Luma open folders and handle "Show in folder" (`org.freedesktop.FileManager1`). Turning it off puts your old one back.
- **Open and Save dialogs.** **Settings → General → Open and Save dialogs** gives browsers, editors and other apps Luma's file chooser, through its own `xdg-desktop-portal` backend (`luma --portal`). It has the sidebar with all your drives, the path bar, the four views, sorting, search in the folder and everything below it, type filters, New Folder, and asks before replacing a file.

### Settings and extensions

`Ctrl+,` opens Settings:

- **General:** default file manager, Open/Save dialogs, default view, hidden files, Git status, terminal, updates.
- **Appearance:** System, Light or Dark, and the icon pack. When the pack has a file manager icon, Luma's windows, menus and dock use it.
- **Shortcuts:** change or turn off any shortcut, grouped by Files, Edit, Go, View, Windows and tabs, and Tools.
- **Extensions:** **Custom Actions** (run as argument lists, never through a shell) and opt-in **Plugins** ([docs/plugins.md](docs/plugins.md)).

## Keyboard shortcuts

Change any of them in **Settings → Shortcuts**. The full list is in [docs/shortcuts.md](docs/shortcuts.md).

| Action | Keys | Action | Keys |
|---|---|---|---|
| Icons / List / Columns / Gallery | `Ctrl+1` / `2` / `3` / `4` | Quick Look | `Space` |
| New / close / reopen tab | `Ctrl+T` / `Ctrl+W` / `Ctrl+Shift+T` | Convert wheel | `Ctrl+Shift+Space` |
| Split View | `F3` | Filter folder | `Ctrl+F` |
| Sidebar | `F9` | Search | `Ctrl+Shift+F` |
| Location bar | `Ctrl+L` | Back / Forward / Up | `Alt+←` / `Alt+→` / `Alt+↑` |
| New folder | `Ctrl+Shift+N` | Rename / Undo | `F2` / `Ctrl+Z` |
| Trash / Delete for good | `Delete` / `Shift+Delete` | Properties / Tags | `Alt+Enter` / `Alt+T` |
| Connect to server | `Ctrl+K` | Add to Favorites | `Ctrl+D` |
| Terminal here | `F4` | Copy path | `Ctrl+Shift+C` |
| Hidden files | `Ctrl+H` | Settings | `Ctrl+,` |

## Command line

```sh
luma                              # open Luma, with your last tabs
luma ~/Projects                   # open a folder
luma --portal                     # run the Open/Save dialog backend
luma --cleanup-run [--dry-run]    # run the scheduled Disk Manager cleanup
RUST_LOG=debug luma               # verbose logs
```

## Questions and fixes

<details><summary><b>Icons look wrong or are missing</b></summary>
Delete <code>~/.cache/luma</code> and restart Luma. You can also switch between your icon pack and Luma's in <b>Settings → Appearance → Icon Pack</b>.
</details>

<details><summary><b>I picked Light, but Luma stays dark</b></summary>
Some theming tools write <code>~/.config/gtk-4.0/gtk.css</code>, which every GTK4 app picks up. Remove or edit that file.
</details>

<details><summary><b>Network folders are empty or won't connect</b></summary>
Install <code>gvfs</code> and <code>gvfs-fuse</code>, then log out and back in.
</details>

<details><summary><b>Google Drive won't mount</b></summary>
Install <code>rclone</code> and <code>fuse3</code>, and check that <code>fusermount3</code> is on your <code>PATH</code>.
</details>

<details><summary><b>Audio or video won't play</b></summary>
Install the GStreamer plugins (<code>gst-plugins-good</code>, <code>gst-libav</code>) and your distribution's GTK4 GStreamer package.
</details>

<details><summary><b>Zip and unzip do nothing</b></summary>
Install <code>bsdtar</code> (<code>libarchive-tools</code> on Ubuntu/Debian, <code>libarchive</code> on Arch). The official packages and the AppImage already include it.
</details>

<details><summary><b>Apps still show another Open/Save dialog</b></summary>
Check that <b>Settings → General → Open and Save dialogs</b> is on, then log out and back in. GTK apps and Firefox read <code>~/.config/environment.d</code> at login; Flatpak and Chromium apps see it at once. For Qt and KDE apps, set <code>QT_QPA_PLATFORMTHEME=xdgdesktopportal</code>. To undo by hand, remove <code>~/.config/environment.d/60-luma-file-chooser.conf</code> and the Luma entry in <code>~/.config/xdg-desktop-portal/</code>.
</details>

<details><summary><b>Where are my settings?</b></summary>
In <code>~/.local/share/luma/luma.sqlite</code>: favorites, tags, tabs, preferences, custom actions and plugins. Delete it to start fresh.
</details>

<details><summary><b>Found a bug or have an idea?</b></summary>
Open an <a href="../../issues">issue</a> with your distribution, how you installed Luma, and the steps to see it. Output from <code>RUST_LOG=debug luma</code> helps a lot.
</details>

## What's next

Planned: a terminal panel, video thumbnails, more list columns (created, permissions, owner), and selecting files by pattern. The full status is in [docs/development.md](docs/development.md#status-against-the-specification).

## Contributing

Building from source, the architecture and the release steps are in **[docs/development.md](docs/development.md)**. Plugins are covered in **[docs/plugins.md](docs/plugins.md)**. What changed in each version is in the **[changelog](CHANGELOG.md)**.

## License

Luma is free software under the **GNU General Public License v3.0**. See [LICENSE](LICENSE).
Contact: <info@ridom.dev>
