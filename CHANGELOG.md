# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [0.12.0] - 2026-12-26

- Share lists the phones paired with Luma Drop, which sends over your own Wi-Fi. When Luma Drop isn't running, nothing is added to the menu.
- Share also appears when folders are selected, if a phone is paired with Luma Drop. The other targets take only files, so they are left out then.

## [0.11.0] - 2026-12-25

- Click the path to type one. The current folder's name and the empty space beside it turn into a text field (`Ctrl+L` still works); a click on a parent folder goes there as before. Folders are suggested as you type: `↑`/`↓` to choose, `Tab` to complete, `Enter` to go. A path to a file opens its folder with the file selected. The Open and Save dialog has the same field.
- The Open and Save dialog has an options menu to sort by name, size or date and to show hidden files, a slider for the icon size, and shows how many items there are and how much is selected. It remembers the sorting and the icon size.
- Converting videos is much faster. When the new format can hold the original picture and sound, they are copied instead of encoded again, which takes about a second and loses nothing. This needs Quality at 85% or more and no change of size or frame rate. Otherwise MP4, MOV and MKV encode about twice as fast as before, and WebM several times faster, though WebM files can come out larger.
- Conversions show the time left, and leave the processor to other programs that need it.
- Smoother movement: the mouse wheel glides, folders slide in when their files are there, menus grow out of their buttons, buttons give a little when pressed, and progress bars move evenly. All of it stays off when animations are turned off in the desktop's settings.
- **Fixed:** Open and Save dialogs could stay at an old version of Luma for good. Turning them on from a copy in a download or build folder tied them to that copy, even after Luma was installed or updated. The installed Luma now takes over when it starts.

## [0.10.0] - 2026-12-22

- The Open and Save dialog has the main window's four views: Icons, List, Columns and Gallery, in the header or with `Ctrl+1` to `Ctrl+4`. It opens in the view you used there last. Columns picks one file at a time; use another view to select several.
- The Open and Save dialog searches. Type in **Search** (`Ctrl+F`) to look through the current folder and every folder below it. The list shows which folder each result is in, and `Esc` goes back to the folder. Up to 1000 results are shown. In Recent, the field filters the list as before.
- The Open and Save dialog lists the same drives as the sidebar, including second SSDs mounted from fstab and drives that aren't mounted yet. Clicking one of those mounts and opens it. Drives you plug in or remove while the dialog is open come and go.
- Share lists phones connected through Zorin Connect and GSConnect.
- **Fixed:** Share said no phone was nearby although KDE Connect could reach one. The menu showed the answer from the time before, and the first one was often asked before KDE Connect had found the phone. It now asks when the menu opens, and has KDE Connect look again when it finds nothing.
- **Fixed:** phones whose KDE Connect ID contains dashes were left out of Share.
- **Fixed:** Luma could crash when the activity island needed more room than the title bar had, for example when clicking it in a narrow window.
- **Fixed:** in the Open and Save dialog, **Save** could be clicked in Recent but did nothing. It is now off until there is a folder to save to.
- **Fixed:** in a short window, the Gallery's preview pushed the strip of files out of view. It now scrolls.

## [0.9.0] - 2026-12-19

- Disk Manager's Cleanup finds a lot more, and lists it in five groups: **System and packages**, **Developer tools**, **Browsers and apps**, **Containers, VMs and AI**, and **Desktop, games and files**. A group with nothing to offer stays hidden.
  - System: pacman's half-finished `download-*` folders, unused packages (`pacman -Rn` of exactly the listed names, or `apt-get autoremove`), unused Flatpak runtimes, old snap revisions, and your own old files in `/tmp` and `/var/tmp`. Files of other users, sockets and pipes there are never offered.
  - Developer tools: Deno, Poetry, Conda, ccache, sccache, Maven, rustup downloads, Puppeteer and Cypress join the caches 0.8.0 added, and Rust toolchains other than the default or active one can be uninstalled through `rustup`.
  - Browsers and apps: caches of Chrome, Chromium, Brave, Firefox, LibreWolf, Zen, Vivaldi, Edge and Opera, and of Electron apps. A browser that is running isn't ticked.
  - Containers, VMs and AI: unused Docker and Podman images and volumes (`system prune`, `volume prune`), Ollama models (`ollama rm`), Hugging Face and PyTorch downloads, and Python virtual environments. With a Docker daemon that only root can reach, the command to run yourself is shown instead.
  - Desktop, games and files: GPU shader caches, the font cache, clipboard history, old installers and archives in Downloads, config backups, Proton prefixes and shader caches Steam left for games that are no longer installed, the default Wine prefix, Lutris runners no game uses, and the umu runtime. Prefixes, installers and backups can hold your own files, so they go to the Trash.
  - With **Also search all my folders** ticked, the scan also finds `node_modules`, Cargo `target`, Python `.venv` and `dist` folders in projects you haven't touched for a while. None are ticked.
- Some cleanups are a choice between ways of doing one job, and now show as one: the package cache can keep two versions of each package (`paccache`, when `pacman-contrib` is installed) or only the installed one (`pacman -Sc`), and the journal can be trimmed to a size or to an age.
- The confirmation lists administrator commands apart from the commands that run as you.
- Commands that run as you (`flatpak`, `docker`, `podman`, `ollama`, `rustup`, `snap`) are found on your `PATH` and in `~/.cargo/bin` and `~/.local/bin`. They are never run as administrator; those still come only from system folders.
- **Fixed:** Luma could crash while the title bar narrowed with GTK 4.24. A title bar control that had collapsed was scaled to zero, which the compositor's blur pass turned into an invalid size.
- **Fixed:** with several windows open, narrowing one moved the title bar controls of the others, and each closed window left its layout rules behind.

## [0.8.0] - 2026-12-18

- Share: right-click files → **Share** to send them to another device or app. The menu is built each time it opens from what this computer has, and lists nothing that isn't installed.
  - Phones that KDE Connect can reach right now, by name. Sending waits for the transfer and says "Sent to …" or why it failed. With KDE Connect installed but no phone in reach, the menu says so.
  - Bluetooth (blueman or GNOME's sender), LocalSend and Telegram.
  - Email, when the default mail app is a mail client. A browser that handles `mailto:` links can't take attachments, so it isn't offered.
  - Shown when the selection is only files, as none of these take folders.
- The app icon follows the icon pack. When the pack draws a file manager (`system-file-manager`, Nautilus, Dolphin, Nemo, Thunar and others), Luma's windows and About dialog use it, and a copy goes to `~/.local/share/icons/hicolor/scalable/apps/dev.ridom.Luma.svg` so docks, menus and task bars show it too, whatever pack they use. With the built-in icons, or a pack without a file manager icon, the copy is removed and Luma's own icon comes back. An icon you put there yourself is never replaced.
- Disk Manager now holds Storage too: **Drives**, **Usage**, **Cleanup**, **Health** and **Schedule** in one window. The main menu and the global menu bar have one **Disk Manager…** entry; **Disk Usage…** in the activity island opens it on the Usage page for the current folder.
- Disk Manager cleans developer and package tool caches: npm, pip, uv, Yarn, pnpm, Bun, node-gyp, the Go build cache, Cargo's downloaded crates, sources and Git checkouts, and paru and yay build files. Gradle and Playwright browsers are listed but not ticked, as they take long to fetch again. Only these fixed folders are emptied; one that is a link to somewhere else is left alone.
- The sidebar's **Devices** lists every drive with files of its own, mounted or not: second SSDs and HDDs mounted from fstab, and partitions that aren't mounted. Clicking one that isn't mounted mounts it through UDisks (asking for your password when the drive needs it) and opens it; right-click offers **Unmount**. Drives are named by their label, else the folder they're mounted at, else their size. Partitions of the running system (`/`, `/boot`, `/home`, `/var`…), swap and encrypted containers stay out.
- **Fixed:** Disk Manager's package cache cleanup on Arch freed nothing. It ran `paccache -r`, which keeps three versions of every package, while the scan offered the whole cache. It now runs `pacman -Sc`, which keeps only the installed version of each package, and the scan shows what that will remove. `pacman-contrib` is no longer needed.
- New optional packages: `udisks2` (mounting drives from the sidebar) and `kdeconnect` (sharing to phones).
- **Fixed:** cleanups that ran administrator commands were recorded as "0 bytes freed". The space they free is now measured on the home and system drives and shown in the summary and history.
- **Fixed:** the Drives page said "No drives found" when the system drive and fstab drives were all there was. It now lists them with their usage.
- **Fixed:** in Usage, small files sometimes showed a full bar.
- **Fixed:** a cleanup group with only some items ticked showed an empty box; it now shows a dash.
- **Fixed:** new source files under `src/core/` were left out of Git by the ignore rule for crash dumps.

## [0.7.1] - 2026-12-16

- **Fixed:** Open and Save dialogs never appeared once they were switched on. Browsers' upload buttons and other apps' file pickers did nothing. At sign-in `xdg-desktop-portal` starts Luma's backend and waits for it, while the backend's GTK and libadwaita startup asked that same portal for desktop settings. Each waited on the other until D-Bus gave up after 25 seconds, and the portal then ran the whole session without a file chooser. The backend no longer asks any portal for anything, so the portal comes up at once with Luma's dialogs.
- **Fixed:** in the Open dialog, Enter did nothing and Down then Enter cancelled it. Keyboard focus sat on the file list instead of a file, so Down moved it out to Cancel. The first file now takes focus once the folder loads, Enter opens the file it is on, and Open is the default button.
- The Open and Save dialogs accept a full file path in the location bar (<kbd>Ctrl</kbd>+<kbd>L</kbd>): opening picks that file, saving goes to its folder and uses its name, and still asks before replacing.
- **Fixed:** in Settings, **Default view** and **Show hidden files** now change the folders already open in every window, not only tabs opened later.
- **Fixed:** the Settings terminal is saved as you type. Before, it was saved only after pressing Enter or the small ✓, and closing Settings first lost it.
- **Fixed:** toggle buttons outside the header bar never looked pressed, so **Settings → Appearance** didn't show whether System, Light or Dark was chosen. The generic button style outranked the pressed style; it no longer does.

## [0.7.0] - 2026-12-14

- Updates: Luma checks GitHub for a new release once a day and, when there is one, shows what's new and offers to install it. **Update** downloads the file built for your installation, checks it against the release's `SHA256SUMS`, installs it and offers to restart; your tabs come back. **Skip this version** and **Later** do what they say. Also in the main menu (**Check for Updates…**) and **Settings → General → Updates**, where the daily check can be turned off.
  - Works for every release file: `.deb` (through apt), `.rpm` (dnf), Arch packages (pacman), the AppImage (replaced in place) and the portable tarball (updated in its own prefix). Package installs ask for your password through polkit; nothing is installed without it. Flatpak, Snap and development builds point you to the release page instead.
  - When GitHub's API limit for your network is used up, the check reads the release page instead.
  - Packagers can build with `LUMA_UPDATER=off` so updates come only from their repository.
- The tarball's `install.sh` renames the new binary into place, so it can update a Luma that is running.
- Luma no longer crashes on start when its unpacked icons were left empty by a crash or power loss; the icon cache is checked and rewritten, and is flushed to disk when unpacked.

- Open and Save dialogs: when an app asks for a file (a browser's upload or download, an editor's Save As, a folder picker), Luma can answer with its own dialog instead of another file manager's. It has the places sidebar, the path bar, a filter, type filters, a name field for saving, New Folder, and asks before replacing a file. Turn it on in **Settings → General → Open and Save dialogs**.
  - Luma ships an `xdg-desktop-portal` backend (`luma --portal`, `luma.portal`) and selects it in the user's portals.conf, so it works on any desktop that runs the portal. GTK and Firefox apps are switched to the portal through `~/.config/environment.d`; they pick it up after logging out and back in. Turning it off puts the previous configuration back.
  - Installs from a tarball or AppImage, or into `/usr/local`, need one file under `/usr/share/xdg-desktop-portal/portals`; Settings offers to put it there and asks for your password first.
- Default file manager: the first time Luma opens it offers, in the activity island, to become your file manager. It sets the folder handler in mimeapps.list for your desktop and takes over "Show in folder" (`org.freedesktop.FileManager1`), and restores the previous handler when switched off. Also in Settings.
- Settings (<kbd>Ctrl</kbd>+<kbd>,</kbd>): one window for default apps, browsing (default view, hidden files, Git status), the terminal, appearance and icons, keyboard shortcuts (now grouped by Files, Edit, Go, View, Windows and tabs, Tools), custom actions and plugins.
- Recent: folders and files sit on two tabs, grouped by Today, Yesterday, This week and Earlier, with the location and the time opened. Each list can be cleared.
- Menus: the main menu is shorter (windows and tabs, places, tools, Settings). The global menu bar gained Edit, Go, Tools and Window menus and Settings.
- Convert and resize files. Right-click → **Convert** lists the formats the selection can become; **Customize…** opens a dialog for size (scale, fit within, crop to fill), quality, audio quality, frame rate, removing sound or metadata, a file size limit and the destination folder.
  - Pictures (PNG, JPEG, WebP, AVIF, GIF, TIFF, BMP, ICO, PDF) through ImageMagick; video and audio (MP4, WebM, MKV, MOV, GIF, MP3, M4A, OGG, Opus, FLAC, WAV) through FFmpeg; PDFs to pictures through poppler-utils; Word, Excel, PowerPoint and OpenDocument files through LibreOffice, in the same locked-down profile as previews.
  - The convert wheel: select files and press Ctrl+Shift+Space. Formats are laid out around the pointer; Customize is in the middle.
  - A file size limit searches for the best quality that fits (pictures), or sets the bit rate from the length (video and audio).
  - Results never replace a file, show progress in the activity island and can be undone.
- Layout: the sidebar is now a glass panel of its own beside the file sheet, and tabs sit as chips inside the sheet, above the location bar. With the sidebar hidden, or when it is collapsed on a narrow window, the sheet takes even margins; the collapsed sidebar floats on an opaque plate.
- An empty folder now says so ("Photos is empty"), with a line on dropping or pasting files. A filter that matches nothing says "No matches". The page lets drops and the right-click menu through to the folder.
- The status line reads "3 of 12 selected · 18.4 MB", in the accent colour while something is selected, and "No items" or "1 item" when that fits better.
- Quick Look keeps a file's details when it can't preview it, and adds a note saying why: amber when you can fix it (a missing tool such as poppler-utils, a password-protected PDF), red when the preview failed.

## [0.6.0] - 2026-12-13

- Quick Look shows PDFs page by page. Pages are drawn by poppler-utils (`pdftoppm`) as they scroll into view and released when far away, so long documents stay light; the first 300 pages are shown. Password-protected PDFs say so.
- Quick Look also shows Word, Excel, PowerPoint, OpenDocument and RTF files as pages when LibreOffice is installed. Each is turned into a PDF once, with a separate LibreOffice profile that has macros and linked content turned off, and kept in `~/.cache/luma/documents` (the 40 most recent). Without LibreOffice, Word and Writer documents show their text.

## [0.5.1] - 2026-11-23

- **Fixed:** previewing an MP3 could crash Luma (in Quick Look, the preview panel and the gallery). GTK's media backend plays through GStreamer's `playbin3`, whose decodebin3 aborts on MP3 streams when they are seeked or restarted (GStreamer 1.28). Audio now plays on Luma's own `playbin` pipeline, which never reaches that code.
- Quick Look redesign: bezel-less, the window takes the shape of its content.
  - Images fill the window over a blurred copy of themselves; videos play edge to edge, sized to their aspect ratio (F or a double-click for full screen).
  - Audio opens a compact player with the cover art, title, artist, a seek bar and ±10 s skips. The same player is used in the preview panel and the gallery.
  - Documents read in a centred column; everything else shows a card with its icon or thumbnail, kind, size and date.
  - Archives (ZIP, TAR and its compressed forms, 7z, RAR, ISO, …) show their contents as a tree with file and folder sizes and totals, read with bsdtar without extracting anything.
  - A floating bar with the name, Open and Close fades out over images and video while the pointer rests.
- Keyboard focus rings are gone from the whole interface.
- Frost design: a redesigned dark mode with the same glass look, and the accent colour now follows the system accent (it was fixed to periwinkle).
- New dependency: GStreamer (`gstreamer`, `gst-plugins-base`) is linked directly for audio playback.

## [0.5.0] - 2026-11-21

- Disk Manager (menu → Disk Manager…, the Storage dialog, or right-click a drive in the sidebar):
  - **Cleanup:** finds the Trash, application caches, thumbnails, old logs, the package cache, the system journal and crash dumps, plus large files and duplicates on request. Shows exactly what will happen before anything is removed, and how much space was really freed.
  - **Health:** reads each drive's SMART data (SATA and NVMe), starts short self-tests, and runs read-only filesystem checks (ext4, vfat, XFS) or a btrfs scrub.
  - **Schedule:** optional unattended cleanup on a systemd user timer, running `luma --cleanup-run` (also usable by hand, with `--dry-run`). It only cleans the user-level things you tick.
  - Administrator tasks use `pkexec`, only from a fixed list, and always show the exact command and ask first. Nothing is repaired.
  - New optional packages: `smartmontools`, `polkit`, `btrfs-progs`, `xfsprogs`, `pacman-contrib`.
- New app icon: frosted-glass folder with papers and the L mark.
- Icon packs: Luma now uses the system's icon pack (including `~/.local/share/icons`) for UI glyphs, folders and file types, and falls back to its own icons where the pack has none. Pick a pack, or the built-in Luma icons, under Appearance → Icon Pack.
- Higher contrast: stronger borders, selection and dimmed text across the UI. No blur or transparency was added.
- Light/dark and accent colour keep following the system setting.

## [0.4.1] - 2026-11-20

This pull request introduces several improvements and fixes across the codebase, focusing on security, stability, and user experience. The most notable changes include preventing passwords from being stored in saved network connections, improving file comparison reliability, enhancing duplicate file search with new traversal controls, and clarifying documentation and UI behaviors.

**Security and privacy improvements:**

* Saved network connection passwords are now scrubbed from both the database and sidebar labels at startup, ensuring that sensitive information is not retained. This includes a migration for existing saved connections and an idempotent test to verify the behavior. (`src/application/state.rs`, [[1]](diffhunk://#diff-89dae648b606502d0486cede5b191006a642ac6415e9ea44ee0e17961494f442R28) [[2]](diffhunk://#diff-89dae648b606502d0486cede5b191006a642ac6415e9ea44ee0e17961494f442R43-R64) [[3]](diffhunk://#diff-89dae648b606502d0486cede5b191006a642ac6415e9ea44ee0e17961494f442R93-R116)

**Stability and correctness:**

* The file comparison function now refuses to compare special files (such as FIFOs), preventing hangs or unexpected behavior. A test is added to ensure that special files are rejected immediately. (`src/core/compare/mod.rs`, [[1]](diffhunk://#diff-efd083547959e1cb88c9220aa872a9ebcf4377700f77949d6930c5cb074f07baR76-R80) [[2]](diffhunk://#diff-efd083547959e1cb88c9220aa872a9ebcf4377700f77949d6930c5cb074f07baR140-R155)

**Duplicate file search enhancements:**

* Introduced the `WalkLimits` struct to control recursive directory traversal, allowing certain trees to be skipped and enforcing same-filesystem restrictions. The duplicate search logic and tests have been updated to use these new controls, ensuring more predictable and efficient scans. (`src/core/duplicates/mod.rs`, [[1]](diffhunk://#diff-60a77ca89f3ad156bd304fcb761b1ca9dc084f5ccbb2020a142546796defc3f5R12) [[2]](diffhunk://#diff-60a77ca89f3ad156bd304fcb761b1ca9dc084f5ccbb2020a142546796defc3f5L30-R39) [[3]](diffhunk://#diff-60a77ca89f3ad156bd304fcb761b1ca9dc084f5ccbb2020a142546796defc3f5R55-R57) [[4]](diffhunk://#diff-60a77ca89f3ad156bd304fcb761b1ca9dc084f5ccbb2020a142546796defc3f5R118-R126) [[5]](diffhunk://#diff-60a77ca89f3ad156bd304fcb761b1ca9dc084f5ccbb2020a142546796defc3f5L147-R159) [[6]](diffhunk://#diff-60a77ca89f3ad156bd304fcb761b1ca9dc084f5ccbb2020a142546796defc3f5R171-R191); `src/core/filesystem/mod.rs`, [[7]](diffhunk://#diff-72dc378c1b47e84fcffc04c3d60b4a1ebae36d36b5026622074527fc26f0cb04R27-R60)

**Application lifecycle and actions:**

* Refactored application state management to use `OnceCell` and `Rc` for safer, more robust initialization and sharing of state between handlers. Added a new "Close window" action with a keyboard shortcut, and improved the quit action to close all windows gracefully. (`src/application/app.rs`, [[1]](diffhunk://#diff-afc8270887cdf193d3d5221ab0f91f759d2aaf6343be3a35df9ec11e0bc68b02R3-R14) [[2]](diffhunk://#diff-afc8270887cdf193d3d5221ab0f91f759d2aaf6343be3a35df9ec11e0bc68b02L18-R34) [[3]](diffhunk://#diff-afc8270887cdf193d3d5221ab0f91f759d2aaf6343be3a35df9ec11e0bc68b02R47-R65) [[4]](diffhunk://#diff-afc8270887cdf193d3d5221ab0f91f759d2aaf6343be3a35df9ec11e0bc68b02R75) [[5]](diffhunk://#diff-afc8270887cdf193d3d5221ab0f91f759d2aaf6343be3a35df9ec11e0bc68b02L56) [[6]](diffhunk://#diff-afc8270887cdf193d3d5221ab0f91f759d2aaf6343be3a35df9ec11e0bc68b02L69-R99) [[7]](diffhunk://#diff-afc8270887cdf193d3d5221ab0f91f759d2aaf6343be3a35df9ec11e0bc68b02R115); `src/application/actions.rs`, [[8]](diffhunk://#diff-6404faef0d7fbd78ca6f05daf6198ccadac8068b9d9a5e77b84a8514b393be0cR25)

**Documentation and UI improvements:**

* Updated documentation to clarify command-line placeholder handling for filenames beginning with `-`, and to note that new security advisories now fail the build. (`docs/plugins.md`, [[1]](diffhunk://#diff-416ed26bd34c304ad067cce7817d8cd1eb513c3b096a3761217b2d0297c6ffb1R15-R16); `docs/development.md`, [[2]](diffhunk://#diff-97db29a7915320e63d41d38a0440360a87055ee8ed03757aa263116dbbb4aabeL88-R88)
* Added a visual fade effect for truncated breadcrumbs in the UI for a smoother appearance. (`data/style.css`, [data/style.cssR135-R136](diffhunk://#diff-64b04ed67ae0ddec074a7f09c5ea46fca5ab8ae4f8e1343126f06ebcffd92a80R135-R136))
* The CI workflow now treats dependency advisories as build failures instead of warnings. (`.github/workflows/ci.yml`, [.github/workflows/ci.ymlL101](diffhunk://#diff-b803fcb7f17ed9235f1e5cb1fcd2f5d3b2838429d4368ae4c57ce4436577f03fL101))

## [0.4.0] - 2026-11-12

- TODO: describe this release.

## [0.3.0] - 2026-11-02

### Added
- **Activity island**: a pill in the middle of the title bar, always visible.
  - Shows where you are. At the top of a drive (Home, `/`, a mount point) it shows the drive's free
    space, and its ring shows how full the drive is. Inside any other folder it shows that folder's
    size, measured in the background, and the ring shows its share of the drive.
  - Shows the selection: one file's name and size, or the count and total size for several.
  - Click it for a card with details: the path and a usage bar with **Disk Usage…**; for a selection,
    its kind, size and modified date with **Properties**. A selected folder's size is measured when
    the card opens.
  - While operations run, it shows a live progress ring. Its card lists each operation with
    progress, speed, time left, pause and cancel. When the work is done, it says what happened
    ("Copied 24 items").
  - Failures stay in the island with the reason and **Retry** until dismissed.
  - Short messages ("Path copied") appear in the island, replacing toasts.
  - Matches the app's theme (light, dark and the system accent). When it needs more room, the
    title bar buttons shrink and slide aside smoothly.
- **Trash** in Favorites: every deleted item from the Home trash and each mounted drive's trash, with
  its original location, deletion time and size. Right-click to **Restore** or **Delete
  Permanently**. **Empty Trash** from the sidebar, the Trash view or the island. Dropping files on
  Trash moves them there.
- **Favorite folders**: **Add to Favorites** / **Remove from Favorites** in a folder's right-click
  menu and in the background menu; <kbd>Ctrl</kbd>+<kbd>D</kbd> adds the selected folders or the
  current one. Favorites appear under Home and the user folders, and can be renamed, removed and
  reordered. Existing bookmarks carry over.
- **Default apps**: files open straight in the default app for their type. The first time a type
  has no default, a chooser asks once, with "Always use for this file type" already ticked. **Open
  With** uses the same chooser and can change the default.
- The location bar accepts `~`, `~/…`, `file://` addresses and paths relative to the current folder.

### Changed
- The Operations button and toasts are gone; the activity island does both jobs.
- Bookmarks are now shown as Favorites, in the Favorites section.
- In the list view, columns adapt to each pane's width: Kind, then Size, then Modified step out so
  names stay readable (split view in particular).
- Names sort naturally ("file2" before "file10"); ties in Size, Kind and Date fall back to the name.

### Fixed
- Clicking empty space in the list or grid view now clears the selection.
- Quick Look closes when you click outside it, but not when the pointer merely leaves its window
  (focus-follows-mouse).
- Folders stay listed before files when sorting in descending order.
- Going up a folder plays the "back" animation instead of the "forward" one.
- Pressing Escape in the location bar restores the current path and returns focus to the files.
- Invalid names in New Folder, New File and Rename (empty, `.`, `..`, containing `/`, too long) now
  explain the problem and keep what you typed, instead of silently doing nothing.
- Progress text no longer starts with a stray " · " before totals are known.
- In split view, file names no longer shrink to a few letters, and the status bars shorten instead
  of pushing the right-hand pane off the window.

## [0.1.0] - 2026-11-02

First release.

### Added
- Browsing: icon, list, column and gallery views; background thumbnails; sorting, filtering,
  hidden files; breadcrumb and editable location bar; back/forward history; mouse side buttons.
- Tabs with restore and reopen, split view, bookmarks, recent folders and files, tags.
- File operations on background threads: copy, move, trash, delete, rename, batch rename,
  new folder/file, drag and drop, clipboard interoperability, conflict resolution,
  pause/cancel/retry, undo.
- Quick Look floating preview with autoplay for audio and video; EXIF, audio-tag and PDF/media metadata.
- Archives (zip, tar.*, 7z, rar read): create, extract, browse, passphrase prompt; Enter extracts.
- Search by name, content, type, size and date; duplicate finder; file compare; properties,
  checksums and a permissions editor.
- Git status badges, branch summary and stage/unstage/discard/commit/pull/push.
- Google Drive through rclone, network locations through GVfs, removable drives, storage overview
  and folder usage analysis.
- Custom actions and declarative plugins; configurable keyboard shortcuts.
- Custom icon family, light/dark themes, animations and responsive layout.
- Packages: Debian, Arch, Fedora, AppImage and a portable binary tarball.
