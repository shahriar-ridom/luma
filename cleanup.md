System & Package Managers
Pacman package cache (/var/cache/pacman/pkg) — sudo paccache -rk2 (keep last 2) or sudo pacman -Scc (clear all)
Orphaned packages — pacman -Qdtq | sudo pacman -Rns -
AUR helper caches (~/.cache/paru, ~/.cache/yay) — paru -Scc / yay -Scc
Leftover pacman download dirs — sudo find /var/cache/pacman/pkg -maxdepth 1 -type d -name 'download-*' -exec rm -rf {} +
Systemd journal logs (/var/log/journal) — sudo journalctl --vacuum-time=7d or --vacuum-size=100M
Crash dumps / coredumps (/var/lib/systemd/coredump) — sudo rm -rf /var/lib/systemd/coredump/*
Flatpak unused runtimes — flatpak uninstall --unused
Snap old revisions (if used) — remove disabled revisions
APT / DNF caches (on Debian/Fedora) — sudo apt autoremove && sudo apt clean / sudo dnf clean all
Trash (~/.local/share/Trash) — rm -rf ~/.local/share/Trash/files/* ~/.local/share/Trash/info/*
Temp files (/tmp, /var/tmp) — usually cleaned on reboot, safe to inspect old leftovers
2. Coding & Language Package Caches
npm (~/.npm) — npm cache clean --force
pnpm (~/.local/share/pnpm/store, ~/.cache/pnpm) — pnpm store prune
Yarn (~/.cache/yarn) — yarn cache clean
Bun (~/.bun/install/cache) — bun pm cache rm
pip (~/.cache/pip) — pip cache purge
uv (~/.cache/uv, ~/.local/share/uv) — uv cache clean
Poetry / Conda (~/.cache/pypoetry, ~/.conda/pkgs) — conda clean --all
Cargo / Rust (~/.cargo/registry/cache, ~/.cargo/git/db, old toolchains in ~/.rustup) — cargo-cache or delete cache folders
Go (~/.cache/go-build, ~/go/pkg/mod) — go clean -cache -modcache
Gradle / Maven (~/.gradle/caches, ~/.m2/repository) — delete cache subdirectories
Deno (~/.cache/deno) — safe to delete
Compiler caches (~/.cache/ccache, ~/.cache/sccache) — ccache -C
Old node_modules / target / dist / .venv folders inside inactive projects — tools like npkill or cargo-sweep find these fast
3. Browsers & Headless Automation
Browser caches — ~/.cache/google-chrome, ~/.cache/BraveSoftware, ~/.cache/mozilla, ~/.cache/librewolf, ~/.cache/zen
Playwright / Puppeteer / Cypress browsers — ~/.cache/ms-playwright, ~/.cache/puppeteer, ~/.cache/Cypress
Electron app caches — ~/.config/<App>/Cache, Code Cache, GPUCache, Service Worker
4. Containers, VMs & Local AI
Docker — docker system prune -a --volumes (careful: removes unused images, containers, and volumes)
Podman — podman system prune -a
Ollama / HuggingFace / PyTorch model caches — ~/.ollama/models, /var/lib/ollama, ~/.cache/huggingface, ~/.cache/torch
Local app VM bundles — e.g., ~/.config/Claude/vm_bundles
Unused Python venvs — check ~/.local/share/*-venv
5. Desktop, Graphics & Misc Caches
GPU shader caches — ~/.cache/mesa_shader_cache, ~/.cache/radv_builtin_shaders, ~/.cache/nvidia, ~/.cache/AMD
Thumbnails — ~/.cache/thumbnails
Font cache — ~/.cache/fontconfig (rebuilt with fc-cache -fv)
Clipboard history — ~/.cache/cliphist
Downloads leftovers — old .AppImage, .zip, .tar.*, .pkg.tar.zst, .iso, .exe installers
Old dotfile / config backups — ~/.config-backup-*, *.bak, ~/backup
App / game compatibility data — Wine/Proton prefixes, ~/.local/share/Steam/steamapps/compatdata, ~/.local/share/umu, Lutris runners
