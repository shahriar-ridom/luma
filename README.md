<p align="center">
  <img src="data/icons/hicolor/scalable/apps/dev.ridom.Luma.svg" width="96" alt="Luma icon">
</p>

<h1 align="center">Luma</h1>

<p align="center">
  <b>A fast, native Linux file manager that feels calm and gets out of your way.</b><br>
  Built in Rust with GTK4 and libadwaita — combining the polish of macOS Finder with the power of Dolphin.
</p>

<p align="center">
  <a href="../../releases/latest"><b>Download</b></a> ·
  <a href="#get-luma">Install</a> ·
  <a href="#features">Features</a> ·
  <a href="#keyboard-shortcuts">Shortcuts</a> ·
  <a href="#questions-and-fixes">Help</a>
</p>

<p align="center">
  <img src="docs/screenshots/list.png" width="820" alt="Luma in dark mode showing list view, glass sidebar, tab chips, Git badges, and the Activity Island">
</p>

## Why Luma?

- **Native & responsive.** Written in Rust on GTK4, libadwaita, and GIO. Folders open instantly, thumbnails load in the background, and heavy file transfers never freeze the window.
- **Calm, modern design.** A floating glass sidebar, tab chips, light and dark Frost themes, system accent color support, and your choice of system icon packs or Luma's built-in icon family.
- **Built-in power tools.** Quick Look for media/PDFs/Office docs/archives, a radial Convert Wheel, batch rename, duplicate finder, file compare, Git integration, tags, Disk Manager, Google Drive, and network shares — without hunting for extensions.
- **Safe by design.** Nothing is silently overwritten, **Undo** (`Ctrl+Z`) reverses renames, moves, copies, conversions, and Trash deletes, commands never run through a shell, and administrator actions always show the exact command and ask via `pkexec`.
- **Works as your system file manager.** One toggle in Settings makes Luma your default file manager and your desktop's Open/Save file chooser (`xdg-desktop-portal`).

### Screenshots

| Light Mode | Icon View |
|---|---|
| ![Luma in light mode](docs/screenshots/light.png) | ![Icon view with image thumbnails](docs/screenshots/grid.png) |

| Gallery View | Quick Look (`Space`) |
|---|---|
| ![Gallery view with large preview and filmstrip](docs/screenshots/gallery.png) | ![Bezel-less Quick Look preview](docs/screenshots/quick-look.png) |

| Context Menu | Convert Wheel (`Ctrl+Shift+Space`) |
|---|---|
| ![Custom right-click context menu](docs/screenshots/context-menu.png) | ![Radial Convert Wheel around the pointer](docs/screenshots/convert-wheel.png) |

<p align="center">
  <img src="docs/screenshots/settings.png" width="760" alt="Luma unified Settings window">
</p>

## Get Luma

Copy this into a terminal. It picks the right package for your distribution, checks it against the release's `SHA256SUMS`, and installs it:

```sh
curl -fsSL https://raw.githubusercontent.com/shahriar-ridom/luma/main/install.sh | sh
```

Ubuntu, Debian, Fedora and Arch-based systems get their native package (you'll be asked for your password once). openSUSE and other distributions get the portable tarball in `~/.local`, and systems whose GTK is too old (such as Ubuntu 22.04) get the AppImage. Where no prebuilt file can run, on musl systems such as Alpine and Void musl or on a CPU other than x86_64 and ARM64, it builds Luma from the release's source code instead: it asks before installing the build tools with your package manager, and borrows a temporary Rust toolchain if yours is missing or too old. Run the same command again to update. Add options after `sh -s --`, for example `... | sh -s -- --appimage` (`--tarball`, `--source`, `--yes`, `--version 0.7.1` and `--dry-run` work too). You can [read the script](install.sh) first.

Or download the package for your system from the **[latest release](../../releases/latest)** yourself.

| Distribution | Package | Install command |
|---|---|---|
| **Ubuntu, Debian, Mint, Pop!_OS** | `luma_<version>_amd64.deb` | `sudo apt install ./luma_*_amd64.deb` |
| **Arch, CachyOS, Manjaro, EndeavourOS** | `luma-<version>-1-x86_64.pkg.tar.zst` | `sudo pacman -U luma-*.pkg.tar.zst` |
| **Fedora** | `luma-<version>-1.<fedora>.x86_64.rpm` | `sudo dnf install ./luma-*.rpm` |
| **Any Linux distro** | `luma-<version>-x86_64.AppImage` | `chmod +x luma-*.AppImage` then run it |
| **Portable tarball** | `luma-<version>-x86_64-linux.tar.gz` | Extract, then run `./install.sh` |

ARM64 (`aarch64` / `arm64`) builds are also provided for Raspberry Pi 5, Apple-silicon Linux, and other ARM devices.

**System requirements:** GTK 4.12+ and libadwaita 1.5+ (Ubuntu 24.04+, Debian 13+, Fedora 40+, or any current rolling distribution). Distribution packages pull dependencies automatically; the AppImage bundles its own libraries.

<details>
<summary><b>Optional extras</b> — install these to unlock additional built-in features</summary>

| Package | Unlocks |
|---|---|
| `git` | Git status badges, branch summary, and Git actions inside repositories |
| `gvfs`, `gvfs-fuse` | Network shares (SFTP, SMB, FTP, WebDAV) and encrypted/password-protected drives |
| `rclone`, `fuse3` | Mount Google Drive directly as a local folder |
| `poppler-utils` | Page-by-page PDF previews in Quick Look, PDF metadata, and PDF-to-image conversion |
| `libreoffice` | Preview & convert Word, Excel, PowerPoint, OpenDocument, and RTF files (in a locked-down, macro-free profile) |
| `ffmpeg` | Video duration/resolution metadata and video/audio conversion |
| `imagemagick` | Image conversion and resizing |
| `smartmontools`, `polkit` | Drive SMART health diagnostics and administrator cleanups in Disk Manager |
| `btrfs-progs`, `xfsprogs` | Btrfs scrubs and read-only XFS checks in Disk Manager |
| `udisks2` | Mounting drives from the sidebar |
| `kdeconnect`, `blueman`, `localsend` | Sharing files to phones and nearby devices from the **Share** menu |
| `gst-plugins-good`, `gst-libav` | Audio and video playback in Quick Look and Gallery view |

```sh
# Ubuntu / Debian
sudo apt install git gvfs gvfs-fuse rclone fuse3 poppler-utils ffmpeg imagemagick smartmontools pkexec

# Arch Linux
sudo pacman -S git gvfs rclone fuse3 poppler ffmpeg imagemagick gst-plugins-good smartmontools polkit udisks2

# Fedora
sudo dnf install git gvfs gvfs-fuse rclone fuse3 poppler-utils ImageMagick smartmontools polkit
```
</details>

<details>
<summary><b>Verify your download</b> (optional)</summary>

Every release ships with `SHA256SUMS` and signed build provenance attestations:

```sh
sha256sum -c SHA256SUMS --ignore-missing
gh attestation verify <file> --repo shahriar-ridom/luma
```
</details>

### Automatic Updates

Luma checks GitHub for a new release once a day and notifies you with release notes and a one-click **Update** button (or **Skip this version** / **Later**). Downloads are verified against the release's `SHA256SUMS` before installing — using `apt`, `dnf`, or `pacman` (with a polkit password prompt), replacing the AppImage in place, or updating a tarball installation in its prefix — and your open tabs are restored on restart. You can also check manually from **Main Menu → Check for Updates…** or toggle daily checks in **Settings → General → Updates**. Packagers can build with `LUMA_UPDATER=off` to disable self-updates.

## Features

### Browsing, Views & Navigation

- **Four view modes:** **Grid / Icons** (`Ctrl+1`) with live zoom and background thumbnails, **List** (`Ctrl+2`) with adaptive columns that stay readable in narrow windows, **Column** (`Ctrl+3`) for Finder-style hierarchy browsing, and **Gallery** (`Ctrl+4`) with a large preview, file details, and bottom filmstrip.
- **Tabs & Split View:** Tabs appear as clean chips above the location bar, restore automatically between sessions, and support reopening closed tabs (`Ctrl+Shift+T`). Press `F3` for dual-pane **Split View**.
- **Glass Sidebar & Places:** Quick access to Home, Desktop, Documents, Downloads, Pictures, Music, Videos, **Favorites** (`Ctrl+D` to pin any folder, reorderable), **Trash**, mounted **Devices**, **Network** shares, **Google Drive**, and **Tags**. Toggle with `F9`; collapses cleanly on narrow windows.
- **Breadcrumb & Location Bar:** Click any path segment to jump up, or press `Ctrl+L` to type paths directly (`~`, `~/…`, `file://`, and relative paths all work). Supports back/forward history (`Alt+←`/`Alt+→`) and mouse side buttons.
- **Instant Filter & Recent History:** Press `Ctrl+F` to filter the current folder as you type. Open **Recent** from the title bar to browse recent folders and files in two tabs, grouped by *Today*, *Yesterday*, *This week*, and *Earlier*.

### Activity Island

A dynamic pill centered in the title bar keeps everything visible without popup clutter:
- Shows your current folder's size (measured in the background) or drive free space with a usage ring.
- Displays your current selection count and total size.
- Click it for a detail card with a storage bar (**Disk Usage…**) or selected file metadata (**Properties**).
- Tracks active file copies, moves, archives, and conversions with a live progress ring, transfer speed, ETA, **Pause**, **Cancel**, and **Retry** on errors.

### Quick Look (`Space`)

Select any file and press `Space` for an instant, bezel-less preview (use arrow keys to step through files, `Enter` to open, `Space` or `Esc` to close):
- **Images:** Edge-to-edge display over a softly blurred backdrop.
- **Video:** Aspect-ratio-matched playback (`F` or double-click for fullscreen).
- **Audio:** Built-in GStreamer player with album art, title/artist tags, seek bar, and ±10s skip controls (also available in Gallery view and the preview panel).
- **PDFs:** Smooth page-by-page scrolling via `poppler-utils` (up to 300 pages, memory-light, detects password-protected files).
- **Office & OpenDocument:** Renders Word, Excel, PowerPoint, ODF, and RTF files as pages using an isolated, macro-free LibreOffice profile (falls back to text extraction for Word/Writer without LibreOffice).
- **Archives:** Inspects `ZIP`, `TAR.*`, `7z`, `RAR`, and `ISO` contents as a collapsible tree with sizes without extracting anything.
- **Helpful fallbacks:** When a file can't be previewed, Quick Look keeps its metadata and explains why (e.g., a missing optional tool or an encrypted PDF).

### Convert & Resize Files (`Ctrl+Shift+Space`)

Convert and resize one or many files directly from the file manager without opening another app:
- **Convert Wheel:** Select files and press `Ctrl+Shift+Space` to summon a radial format wheel right around your cursor. Press `1`–`8` for one-click conversion or click **Customize** in the center.
- **Supported formats:**
  - **Images** (via ImageMagick): `PNG`, `JPEG`, `WebP`, `AVIF`, `GIF`, `TIFF`, `BMP`, `ICO`, `PDF`
  - **Video & Audio** (via FFmpeg): `MP4`, `WebM`, `MKV`, `MOV`, `GIF`, `MP3`, `M4A`, `OGG`, `Opus`, `FLAC`, `WAV`
  - **PDFs** (via `poppler-utils`): convert pages to images
  - **Documents** (via LibreOffice): Word, Excel, PowerPoint, and OpenDocument formats
- **Custom options:** Scale, fit within dimensions, or crop to fill; set image/audio quality and frame rate; strip audio or metadata; set a **target file-size limit** (automatically finds the best quality or bitrate that fits); choose destination folder. Outputs never overwrite existing files, show live progress in the Activity Island, and can be undone.

### File Operations, Safety & Archives

- **Non-destructive by default:** Copy, move, rename, batch rename, and delete run on background threads. Conflicts open a clear dialog instead of silently overwriting. Cross-drive moves delete the source only after the copy succeeds completely.
- **Undo (`Ctrl+Z`):** Takes back renames, moves, copies, conversions, and moves to Trash.
- **Unified Trash:** View deleted items from Home and all mounted drives in one place with original paths and deletion dates; restore or permanently delete individually, or empty Trash from the sidebar.
- **Full Archive Support:** Create archives, extract (`Enter` extracts, or right-click → **Extract Here** / **Extract To…**), browse contents without extracting, and handle encrypted archives with passphrase prompts.

### Search, Duplicates, Compare & Properties

- **Deep File Search (`Ctrl+Shift+F`):** Search recursively by filename, text content, file type, size, and modified date, with saved query history.
- **Duplicate Finder:** Scan folders for identical files and safely send duplicates to the Trash while always keeping at least one copy.
- **File Compare:** Compare two files side by side directly from the context menu or Tools menu.
- **Rich Properties (`Alt+Enter`):** Inspect EXIF camera data, audio tags, PDF/media metadata, cryptographic checksums, and edit file permissions (without following symlinks).

### Tags & Git Integration

- **File Tags (`Alt+T`):** Organize files across folders with custom tags and filter them from the sidebar.
- **Built-in Git Support:** Repositories show inline status badges (`M`, `A`, `D`, `R`, `U`, `!`), a branch and ahead/behind summary in the status bar, and context actions to **Stage**, **Unstage**, **Discard**, **Commit**, **Pull**, and **Push**. Luma disables untrusted repository config hooks (`core.fsmonitor`, `core.hooksPath`, `protocol.ext`) when inspecting folders.

### Cloud, Network Shares & Removable Drives

- **Google Drive:** Connect and mount Google Drive folders directly in the sidebar via `rclone` and `fuse3`.
- **Network Locations (`Ctrl+K`):** Connect to `SFTP`, `SMB`, `FTP`, and `WebDAV` servers through GVfs. Saved connections never store or display passwords in plain text.
- **Share:** Right-click files → **Share** to send them to phones reachable through KDE Connect, over Bluetooth, with LocalSend, to Telegram, or by email. The list shows only what this computer has.
- **Drives & Storage Analysis:** Mount/eject removable USB drives from the sidebar, and see every drive's capacity and each folder's size in **Disk Manager**.

### Disk Manager (Drives, Usage, Cleanup, Health & Schedules)

Open from **Main Menu → Disk Manager…**, the info island's **Disk Usage…**, or by right-clicking a drive in the sidebar:
- **Drives:** Every mounted drive, including the system and fstab drives, with used and free space, open and eject.
- **Usage:** Folder sizes as bars; click a folder to go into it.
- **Cleanup:** Scans Trash, app caches, thumbnails, old logs, developer tool caches (npm, pip, uv, Cargo, Go, Gradle, paru/yay and more), the package manager cache (on Arch, `pacman -Sc` keeps only the installed version of each package), systemd journal, crash dumps, large files, and duplicates. Shows exactly what will be deleted before taking action and reports how much space was freed.
- **Drive Health:** Reads SATA and NVMe SMART health metrics, runs short self-tests, and triggers read-only filesystem checks (`ext4`, `vfat`, `XFS`) or `btrfs` scrubs.
- **Scheduled Cleanup:** Optionally enable unattended user-level cleanup on a `systemd` user timer (`luma --cleanup-run`, also runnable manually with `--dry-run`). Administrator actions use `pkexec` from a fixed allowlist and always display the exact command first.

### Desktop Integration (Default File Manager & Open/Save Portal)

- **Default File Manager:** Toggle **Settings → General → Default file manager** to register Luma as your system folder handler (`mimeapps.list`) and take over "Show in folder" (`org.freedesktop.FileManager1`). Turning it off restores your previous file manager automatically.
- **System Open & Save Dialogs:** Toggle **Settings → General → Open and Save dialogs** to let browsers, editors, and desktop apps use Luma's own file chooser (powered by Luma's built-in `xdg-desktop-portal` backend, `luma --portal`). Includes the places sidebar, path bar, filter, type filters, New Folder, and overwrite confirmation.

### Customization, Custom Actions & Plugins

Press `Ctrl+,` to open the unified **Settings** window:
- **General:** Default file manager, Open/Save portal, default view, hidden files, Git status toggle, preferred terminal emulator, and automatic updates.
- **Appearance:** Light, Dark, or System color scheme (follows your system accent color) and **Icon Pack** selector (use your system icon theme or Luma's built-in icons). Luma's own app icon follows the pack too: when the pack draws a file manager icon, windows, menus and docks use it.
- **Shortcuts:** Rebind or disable any keyboard shortcut, organized by category (*Files*, *Edit*, *Go*, *View*, *Windows and tabs*, *Tools*).
- **Extensions:** Add **Custom Actions** (run directly as argument lists, never through a shell) and enable opt-in declarative **Plugins** (see [docs/plugins.md](docs/plugins.md)).

## Keyboard Shortcuts

Every shortcut can be customized in **Settings → Shortcuts** (`Ctrl+,`). See [docs/shortcuts.md](docs/shortcuts.md) for the complete list.

| Action | Shortcut | Action | Shortcut |
|---|---|---|---|
| Grid / List / Column / Gallery view | `Ctrl+1` / `2` / `3` / `4` | Quick Look preview | `Space` |
| New tab / Close tab / Reopen tab | `Ctrl+T` / `Ctrl+W` / `Ctrl+Shift+T` | Convert Wheel | `Ctrl+Shift+Space` |
| Toggle Split View | `F3` | Filter current folder | `Ctrl+F` |
| Toggle Sidebar | `F9` | Search files | `Ctrl+Shift+F` |
| Focus location bar | `Ctrl+L` | Back / Forward / Up | `Alt+←` / `Alt+→` / `Alt+↑` |
| New folder | `Ctrl+Shift+N` | Rename / Undo | `F2` / `Ctrl+Z` |
| Move to Trash / Delete permanently | `Delete` / `Shift+Delete` | Properties / Edit tags | `Alt+Enter` / `Alt+T` |
| Connect to server | `Ctrl+K` | Add to Favorites | `Ctrl+D` |
| Open terminal here | `F4` | Copy path | `Ctrl+Shift+C` |
| Toggle hidden files | `Ctrl+H` | Settings | `Ctrl+,` |

## Command Line

```sh
luma                                      # open Luma (restores previous tabs)
luma ~/Projects                           # open a specific folder
luma --portal                             # run the xdg-desktop-portal file chooser backend
luma --cleanup-run [--dry-run]            # run scheduled user-level Disk Manager cleanup
RUST_LOG=debug luma                       # run with verbose debug logging
```

## Questions and Fixes

<details><summary><b>Icons look odd or are missing</b></summary>
Delete <code>~/.cache/luma</code> and restart Luma so it regenerates its icon cache. You can also switch between your system icon pack and the built-in Luma pack in <b>Settings → Appearance → Icon Pack</b>.
</details>

<details><summary><b>I picked Light mode, but Luma stays dark</b></summary>
Some desktop theming tools write overrides to <code>~/.config/gtk-4.0/gtk.css</code>, which GTK4 applications inherit. Remove or adjust that override to let Luma control its color scheme.
</details>

<details><summary><b>Network folders are empty or won't connect</b></summary>
Install <code>gvfs</code> and <code>gvfs-fuse</code>, then log out and back in so the GVfs background daemon starts.
</details>

<details><summary><b>Google Drive won't mount</b></summary>
Install <code>rclone</code> and <code>fuse3</code>, and verify that <code>fusermount3</code> is available on your <code>PATH</code>.
</details>

<details><summary><b>Audio or video won't play in Quick Look</b></summary>
Install GStreamer plugins (<code>gst-plugins-good</code>, <code>gst-libav</code>) and your distribution's GTK4 GStreamer media package.
</details>

<details><summary><b>Zip/unzip does nothing</b></summary>
Install <code>bsdtar</code> (<code>libarchive-tools</code> on Ubuntu/Debian, <code>libarchive</code> on Arch). Official Debian, Arch, Fedora, and AppImage builds include it automatically.
</details>

<details><summary><b>Apps still open another file manager's Open/Save dialog</b></summary>
Make sure <b>Settings → General → Open and Save dialogs</b> is enabled, then log out and back in (GTK apps and Firefox read <code>~/.config/environment.d</code> at login; Flatpak and Chromium apps pick it up right away). For Qt/KDE apps, set <code>QT_QPA_PLATFORMTHEME=xdgdesktopportal</code>. To revert manually, remove <code>~/.config/environment.d/60-luma-file-chooser.conf</code> and the Luma entry in <code>~/.config/xdg-desktop-portal/</code>.
</details>

<details><summary><b>Where does Luma store its settings and database?</b></summary>
Everything is stored in <code>~/.local/share/luma/luma.sqlite</code> (bookmarks, tags, tabs, preferences, custom actions, plugins). Delete that file to reset Luma to defaults.
</details>

<details><summary><b>Found a bug or want to request a feature?</b></summary>
Open an <a href="../../issues">issue</a> with your distribution, install method, and steps to reproduce. Attaching output from <code>RUST_LOG=debug luma</code> helps tremendously.
</details>

## What's Planned

Planned features not yet built include an embedded terminal panel, video thumbnails in file views, additional configurable list columns (created date, permissions, owner), and selecting files by pattern. See [docs/development.md](docs/development.md#status-against-the-specification) for the full status matrix.

## For Contributors

Want to build from source, explore the architecture, or cut a release? Start with **[docs/development.md](docs/development.md)** and **[docs/plugins.md](docs/plugins.md)**.

## License

Luma is free software released under the **GNU General Public License v3.0** — see [LICENSE](LICENSE).
Contact: <info@ridom.dev>
