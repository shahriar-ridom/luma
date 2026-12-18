#!/bin/sh
# Install Luma with one command. It picks the right package for your Linux distribution:
#
#   curl -fsSL https://raw.githubusercontent.com/shahriar-ridom/luma/main/install.sh | sh
#
#   Ubuntu, Debian, Mint, Pop!_OS ...   the .deb, through apt
#   Fedora                              the .rpm, through dnf
#   Arch, CachyOS, Manjaro, EndeavourOS the package, through pacman
#   openSUSE                            the GTK libraries through zypper, then the portable tarball
#   anything else                       the portable tarball in ~/.local, or the AppImage when
#                                       the system's GTK 4 or libadwaita is missing or too old
#   musl (Alpine, Void musl ...) or     built from source, since no prebuilt build runs there
#   a CPU other than x86_64 / ARM64
#
# Every download is checked against the release's SHA256SUMS before it is installed. Packages
# ask for your password once (sudo or doas); the tarball and AppImage install for your user only.
# Running it again updates Luma to the latest release.
#
# Options (when piping, pass them after `sh -s --`, for example `... | sh -s -- --appimage`):
#   --appimage         install the AppImage instead of a package
#   --tarball          install the portable tarball instead of a package
#   --source           build from source and install it to ~/.local
#   -y, --yes          install build tools without asking first (for --source)
#   --version X.Y.Z    install that release instead of the latest
#   --dry-run          show what would be installed and change nothing
#   -h, --help         show this help
#
# The environment variable LUMA_VERSION works like --version.

set -eu

REPO=shahriar-ridom/luma
RELEASES="https://github.com/$REPO/releases"

say() { printf '%s\n' "$*"; }
step() { printf '==> %s\n' "$*"; }
warn() { printf 'Warning: %s\n' "$*" >&2; }
die() {
	printf 'Error: %s\n' "$*" >&2
	exit 1
}

usage() {
	cat <<EOF
Install Luma, picking the right package for this Linux distribution.

  curl -fsSL https://raw.githubusercontent.com/$REPO/main/install.sh | sh

Options (when piping, pass them after 'sh -s --'):
  --appimage         install the AppImage instead of a package
  --tarball          install the portable tarball instead of a package
  --source           build from source and install it to ~/.local
  -y, --yes          install build tools without asking first (for --source)
  --version X.Y.Z    install that release instead of the latest
  --dry-run          show what would be installed and change nothing
  -h, --help         show this help

Every package is on $RELEASES/latest
EOF
}

# --- downloads -------------------------------------------------------------------------------

fetch() { # URL FILE
	if command -v curl >/dev/null 2>&1; then
		curl -fsSL --proto '=https' --tlsv1.2 --retry 3 -o "$2" "$1"
	elif command -v wget >/dev/null 2>&1; then
		wget -q --https-only -O "$2" "$1"
	else
		die "Luma's installer needs curl or wget. Install one of them and run it again."
	fi
}

sha256_of() { # FILE
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum "$1" | cut -d' ' -f1
	elif command -v shasum >/dev/null 2>&1; then
		shasum -a 256 "$1" | cut -d' ' -f1
	elif command -v openssl >/dev/null 2>&1; then
		openssl dgst -sha256 "$1" | sed 's/^.*= *//'
	else
		die "Can't check the download: no sha256sum, shasum or openssl found."
	fi
}

# The file names in SHA256SUMS ("HASH  NAME", or "HASH *NAME" for binary mode).
sum_names() {
	sed 's/^[0-9a-fA-F]*[[:space:]]*\*\{0,1\}//' "$sums"
}

# The release file whose name matches an extended regular expression.
asset_matching() { # REGEX
	sum_names | grep -E "$1" | grep -v -e debug -e debugsource | head -n 1
}

# The SHA-256 that SHA256SUMS lists for a file.
expected_sum() { # NAME
	while read -r hash name; do
		if [ "${name#\*}" = "$1" ]; then
			say "$hash"
			return
		fi
	done <"$sums"
}

download() { # NAME -> sets $file
	file="$tmp/$1"
	step "Downloading $1"
	fetch "$base/$1" "$file" || die "Couldn't download $1 from $base"
	expected=$(expected_sum "$1")
	[ -n "$expected" ] || die "$1 is not listed in SHA256SUMS."
	actual=$(sha256_of "$file")
	[ "$expected" = "$actual" ] || die "$1 failed its checksum (expected $expected, got $actual). Nothing was installed."
	chmod 644 "$file"
}

# --- the system ------------------------------------------------------------------------------

os_field() { # KEY
	sed -n "s/^$1=//p" /etc/os-release 2>/dev/null | head -n 1 | tr -d "\"'"
}

as_root() {
	if [ "$(id -u)" = 0 ]; then
		"$@"
	elif command -v sudo >/dev/null 2>&1; then
		sudo "$@"
	elif command -v doas >/dev/null 2>&1; then
		doas "$@"
	else
		die "Installing a package needs sudo or doas. Run this as root, or add --tarball to install for your user only."
	fi
}

# True when the system has GTK 4.12+ and libadwaita 1.5+, which the tarball needs. Looks for a
# function each version added: gtk_list_view_scroll_to (4.12) and adw_dialog_new (1.5).
has_gui_libs() {
	gtk="" adw=""
	for d in /usr/lib64 /usr/lib /usr/lib/x86_64-linux-gnu /usr/lib/aarch64-linux-gnu /lib64 /lib; do
		[ -z "$gtk" ] && [ -e "$d/libgtk-4.so.1" ] && gtk="$d/libgtk-4.so.1"
		[ -z "$adw" ] && [ -e "$d/libadwaita-1.so.0" ] && adw="$d/libadwaita-1.so.0"
	done
	[ -n "$gtk" ] && [ -n "$adw" ] &&
		grep -q gtk_list_view_scroll_to "$gtk" 2>/dev/null &&
		grep -q adw_dialog_new "$adw" 2>/dev/null
}

user_prefix() {
	if [ "$(id -u)" = 0 ]; then say /usr/local; else say "${HOME:?HOME is not set}/.local"; fi
}

# --- install methods -------------------------------------------------------------------------

install_deb() {
	download "$asset"
	step "Installing $asset with apt"
	as_root env DEBIAN_FRONTEND=noninteractive apt-get update -q ||
		warn "apt-get update reported a problem. Trying the install anyway."
	# Check first that apt can meet the dependencies (GTK 4.12+ and libadwaita 1.5+, from
	# Ubuntu 24.04 and Debian 13). Older systems get the AppImage, which brings its own.
	if ! as_root env DEBIAN_FRONTEND=noninteractive apt-get install -s "$file" >/dev/null 2>&1; then
		warn "This system's packages are too old for Luma's .deb (it needs Ubuntu 24.04+ or Debian 13+)."
		warn "Installing the AppImage instead, which brings its own libraries."
		method=appimage
		asset=$(asset_matching "^luma-.*-$arch\\.AppImage\$")
		install_appimage
		return
	fi
	as_root env DEBIAN_FRONTEND=noninteractive apt-get install -y "$file"
}

install_rpm() {
	download "$asset"
	step "Installing $asset with dnf"
	as_root dnf install -y "$file"
}

install_pacman() {
	download "$asset"
	step "Installing $asset with pacman"
	as_root pacman -U --noconfirm --needed "$file" ||
		die "pacman couldn't install Luma. If it couldn't find a dependency, update your system with 'sudo pacman -Syu' and run this again."
}

install_tarball() {
	download "$asset"
	prefix=$(user_prefix)
	step "Installing $asset to $prefix"
	tar -xzf "$file" -C "$tmp"
	dir="$tmp/${asset%.tar.gz}"
	[ -f "$dir/install.sh" ] || die "The tarball has no install.sh."
	sh "$dir/install.sh" --prefix "$prefix"
	check_libs
}

# The tarball and a build from source use the system's libraries. Name any that are missing.
check_libs() {
	command -v ldd >/dev/null 2>&1 || return 0
	missing=$(ldd "$prefix/bin/luma" 2>/dev/null | sed -n 's/^[[:space:]]*\([^[:space:]]*\) => not found.*/\1/p' | tr '\n' ' ' | sed 's/ $//')
	if [ -n "$missing" ]; then
		warn "Luma needs these libraries, which aren't installed: $missing"
		if [ "$method" = source ]; then
			warn "Install them with your package manager."
		else
			warn "Install them with your package manager, or use the AppImage instead: add --appimage."
		fi
	fi
}

install_appimage() {
	download "$asset"
	prefix=$(user_prefix)
	bindir="$prefix/bin"
	dest="$bindir/luma"
	step "Installing $asset as $dest"
	mkdir -p "$bindir"
	# Put the file next to the old one and rename it over, so a running Luma keeps its copy.
	cp "$file" "$bindir/.luma.new"
	chmod 755 "$bindir/.luma.new"
	mv -f "$bindir/.luma.new" "$dest"

	# Add Luma to the app menu with the AppImage's own icon and desktop file. This needs no FUSE.
	if (cd "$tmp" && "$dest" --appimage-extract 'usr/share/applications/*' >/dev/null 2>&1 &&
		"$dest" --appimage-extract 'usr/share/icons/*' >/dev/null 2>&1); then
		share="$prefix/share"
		mkdir -p "$share/applications" "$share/icons"
		cp -R "$tmp/squashfs-root/usr/share/icons/hicolor" "$share/icons/"
		sed "s|^Exec=luma|Exec=\"$dest\"|" "$tmp/squashfs-root/usr/share/applications/dev.ridom.Luma.desktop" \
			>"$share/applications/dev.ridom.Luma.desktop"
		if command -v update-desktop-database >/dev/null 2>&1; then
			update-desktop-database "$share/applications" 2>/dev/null || true
		fi
		if command -v gtk-update-icon-cache >/dev/null 2>&1; then
			gtk-update-icon-cache -q -t "$share/icons/hicolor" 2>/dev/null || true
		fi
	else
		warn "Couldn't add Luma to the app menu. Run it with: $dest"
	fi
	if ! command -v fusermount3 >/dev/null 2>&1 && ! command -v fusermount >/dev/null 2>&1; then
		warn "AppImages need FUSE to start. Install your distribution's fuse3 package."
	fi
}

install_suse_libs() {
	step "Installing GTK 4 and libadwaita with zypper"
	as_root zypper --non-interactive install --no-recommends \
		libgtk-4-1 libadwaita-1-0 libsqlite3-0 bsdtar shared-mime-info gstreamer-plugins-base ||
		warn "zypper couldn't install every library Luma needs."
}

# --- building from source --------------------------------------------------------------------

# True when version $1 is at least $2, comparing numbers part by part (1.88.0 >= 1.88).
version_at_least() { # HAVE WANT
	have=$1 want=$2
	while [ -n "$want" ]; do
		h=$(printf '%s' "${have%%.*}" | tr -cd 0-9)
		w=$(printf '%s' "${want%%.*}" | tr -cd 0-9)
		[ "${h:-0}" -gt "${w:-0}" ] && return 0
		[ "${h:-0}" -lt "${w:-0}" ] && return 1
		case "$have" in *.*) have=${have#*.} ;; *) have="" ;; esac
		case "$want" in *.*) want=${want#*.} ;; *) want="" ;; esac
	done
	return 0
}

# Asks on the terminal, since the script itself may be arriving on standard input.
confirm() { # QUESTION
	[ "$yes" = 1 ] && return 0
	(exec </dev/tty) 2>/dev/null || return 1
	printf '%s [Y/n] ' "$1" >/dev/tty
	read -r answer </dev/tty || return 1
	case "$answer" in "" | [Yy]*) return 0 ;; *) return 1 ;; esac
}

# What the build still needs, as a list for people to read. Empty when nothing is missing.
build_needs() {
	needs=""
	command -v cc >/dev/null 2>&1 || command -v gcc >/dev/null 2>&1 || needs="$needs, a C compiler"
	command -v make >/dev/null 2>&1 || needs="$needs, make"
	if command -v pkg-config >/dev/null 2>&1; then
		pkg-config --atleast-version=4.12 gtk4 2>/dev/null || needs="$needs, GTK 4.12+ development files"
		pkg-config --atleast-version=1.5 libadwaita-1 2>/dev/null || needs="$needs, libadwaita 1.5+ development files"
		pkg-config --exists sqlite3 2>/dev/null || needs="$needs, SQLite development files"
		pkg-config --exists gstreamer-1.0 2>/dev/null || needs="$needs, GStreamer development files"
	else
		needs="$needs, pkg-config, development files for GTK 4.12+, libadwaita 1.5+, SQLite and GStreamer"
	fi
	command -v bsdtar >/dev/null 2>&1 || needs="$needs, bsdtar (libarchive)"
	say "${needs#, }"
}

# The packages that give the build what it needs, for the package managers we know.
# Sets $pm and $pkgs; $rustpkg is the distribution's Rust, used only when no Rust is installed.
build_packages() {
	pm="" pkgs="" rustpkg=""
	if command -v apt-get >/dev/null 2>&1; then
		# Debian's and Ubuntu's Rust is usually older than Luma needs, so a temporary one is used.
		pm=apt pkgs="build-essential pkg-config libgtk-4-dev libadwaita-1-dev libsqlite3-dev libgstreamer1.0-dev gstreamer1.0-plugins-base libarchive-tools shared-mime-info"
	elif command -v dnf >/dev/null 2>&1; then
		pm=dnf rustpkg=cargo pkgs="gcc make pkgconf-pkg-config gtk4-devel libadwaita-devel sqlite-devel gstreamer1-devel gstreamer1-plugins-base bsdtar shared-mime-info"
	elif command -v pacman >/dev/null 2>&1; then
		pm=pacman rustpkg=rust pkgs="base-devel gtk4 libadwaita sqlite gstreamer gst-plugins-base libarchive shared-mime-info"
	elif command -v zypper >/dev/null 2>&1; then
		pm=zypper rustpkg=cargo pkgs="gcc make pkgconf-pkg-config gtk4-devel libadwaita-devel sqlite3-devel gstreamer-devel gstreamer-plugins-base bsdtar shared-mime-info"
	elif command -v apk >/dev/null 2>&1; then
		pm=apk rustpkg=cargo pkgs="build-base findutils pkgconf gtk4.0-dev libadwaita-dev sqlite-dev gstreamer-dev gst-plugins-base libarchive-tools shared-mime-info"
	elif command -v xbps-install >/dev/null 2>&1; then
		pm=xbps rustpkg=cargo pkgs="base-devel pkg-config gtk4-devel libadwaita-devel sqlite-devel gstreamer1-devel gst-plugins-base1 bsdtar shared-mime-info"
	fi
	if [ -n "$rustpkg" ] && ! find_cargo quiet; then pkgs="$pkgs $rustpkg"; fi
}

install_packages() { # PACKAGES...
	case "$pm" in
	apt)
		as_root env DEBIAN_FRONTEND=noninteractive apt-get update -q || warn "apt-get update reported a problem."
		as_root env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "$@"
		;;
	dnf) as_root dnf install -y "$@" ;;
	pacman) as_root pacman -S --needed --noconfirm "$@" ;;
	zypper) as_root zypper --non-interactive install --no-recommends "$@" ;;
	apk) as_root apk add "$@" ;;
	xbps) as_root xbps-install -Sy "$@" ;;
	esac
}

# Finds a Rust new enough for this source (rust-version in Cargo.toml). Sets $cargo.
find_cargo() { # [quiet]
	for c in "$(command -v cargo 2>/dev/null)" "${HOME:-/nonexistent}/.cargo/bin/cargo"; do
		if [ -z "$c" ] || [ ! -x "$c" ]; then continue; fi
		rustc="${c%/cargo}/rustc"
		[ -x "$rustc" ] || rustc=$(command -v rustc 2>/dev/null) || continue
		have=$("$rustc" --version 2>/dev/null | cut -d' ' -f2)
		if [ -n "$have" ] && version_at_least "$have" "${rustver:-1.88}"; then
			cargo=$c
			return 0
		fi
		[ "${1:-}" = quiet ] || say "Found Rust $have, but Luma needs ${rustver:-1.88} or newer."
	done
	return 1
}

# Downloads rustup into the build folder and installs a Rust toolchain there. It is deleted
# with the build folder, so nothing is left in your home.
temporary_rust() {
	case "$(uname -m)" in
	x86_64 | amd64) cpu=x86_64 ;;
	aarch64 | arm64) cpu=aarch64 ;;
	riscv64) cpu=riscv64gc ;;
	ppc64le) cpu=powerpc64le ;;
	s390x | loongarch64 | i686) cpu=$(uname -m) ;;
	i386 | i586) cpu=i686 ;;
	*) die "Rust ${rustver:-1.88}+ is needed to build Luma. Install it from https://rustup.rs and run this again." ;;
	esac
	triple="$cpu-unknown-linux-$libc"
	url="https://static.rust-lang.org/rustup/dist/$triple/rustup-init"
	step "Downloading a temporary Rust toolchain ($triple)"
	fetch "$url" "$build/rustup-init" || die "Couldn't download rustup for $triple. Install Rust from https://rustup.rs and run this again."
	fetch "$url.sha256" "$build/rustup-init.sha256" || die "Couldn't download rustup's checksum."
	[ "$(sha256_of "$build/rustup-init")" = "$(cut -d' ' -f1 "$build/rustup-init.sha256")" ] ||
		die "rustup failed its checksum. Nothing was installed."
	chmod 755 "$build/rustup-init"
	RUSTUP_HOME="$build/rustup" CARGO_HOME="$build/cargo" \
		"$build/rustup-init" -y --quiet --profile minimal --no-modify-path --default-toolchain stable ||
		die "rustup couldn't install Rust."
	export RUSTUP_HOME="$build/rustup" CARGO_HOME="$build/cargo"
	cargo="$build/cargo/bin/cargo"
	# rustup's musl Rust links statically by default, which GTK can't do.
	[ "$libc" = musl ] && export RUSTFLAGS="${RUSTFLAGS:-} -C target-feature=-crt-static"
	return 0
}

install_source() {
	tag="v$release"
	build=$(mktemp -d "${TMPDIR:-/tmp}/luma-build.XXXXXX")
	step "Downloading Luma's source code ($tag)"
	# GitHub's archive of the release tag. Cargo.lock pins every crate and its checksum.
	fetch "https://github.com/$REPO/archive/refs/tags/$tag.tar.gz" "$build/source.tar.gz" ||
		die "Couldn't download the source code for $tag."
	mkdir "$build/source"
	tar -xzf "$build/source.tar.gz" -C "$build/source"
	src=$(find "$build/source" -mindepth 1 -maxdepth 1 -type d | head -n 1)
	[ -f "$src/Cargo.toml" ] || die "The source archive for $tag has no Cargo.toml."
	rustver=$(sed -n 's/^rust-version *= *"\(.*\)"/\1/p' "$src/Cargo.toml" | head -n 1)

	# Build tools and libraries, from the package manager when we know it.
	needs=$(build_needs)
	build_packages
	if [ -n "$needs" ] || { [ -n "$rustpkg" ] && ! find_cargo quiet; }; then
		[ -n "$pm" ] || die "To build Luma, first install: ${needs:-Rust ${rustver:-1.88}+}. Then run this again."
		[ -n "$needs" ] && say "The build needs: $needs."
		# shellcheck disable=SC2086 # $pkgs is a list of package names
		confirm "Install these with $pm: $pkgs?" ||
			die "Not installing build tools. Run this again with --yes to install them, or install them yourself: $pkgs"
		step "Installing build tools with $pm"
		# shellcheck disable=SC2086
		install_packages $pkgs || die "$pm couldn't install the build tools."
		needs=$(build_needs)
		[ -z "$needs" ] || die "Still missing after the install: $needs. Luma needs GTK 4.12+ and libadwaita 1.5+, which this system may not have yet."
	fi

	if ! find_cargo; then
		confirm "Download a temporary Rust toolchain (about 300 MB) for this build? It's deleted afterwards." ||
			die "Not downloading Rust. Install Rust ${rustver:-1.88}+ from https://rustup.rs, or add --yes."
		temporary_rust
	fi
	# Keep downloaded crates in the build folder too, unless you use your own Rust setup.
	case "$cargo" in "${HOME:-/nonexistent}/.cargo/"*) ;; *) export CARGO_HOME="${CARGO_HOME:-$build/cargo}" ;; esac

	step "Building Luma $release (this takes a few minutes)"
	# Updates come from this script, so the built-in updater (which installs prebuilt files) is off.
	(cd "$src" && LUMA_UPDATER=off CARGO_TARGET_DIR="$build/target" "$cargo" build --release --locked) ||
		die "The build failed. The messages above say why."

	prefix=$(user_prefix)
	step "Installing Luma to $prefix"
	stage="$build/stage"
	(cd "$src" && make install DESTDIR="$stage" PREFIX=/ BINARY="$build/target/release/luma") >/dev/null ||
		die "Couldn't lay out the built files."
	# Same layout as the portable tarball: the portal files need a system prefix, and Luma's
	# Settings sets up the Open and Save dialogs itself.
	rm -rf "$stage/share/xdg-desktop-portal" "$stage/share/dbus-1"
	sh "$src/packaging/linux-binary/install.sh" --help >/dev/null 2>&1 || die "The source has no tarball installer."
	cp "$src/packaging/linux-binary/install.sh" "$stage/install.sh"
	sh "$stage/install.sh" --prefix "$prefix"
	check_libs
}

# --- main ------------------------------------------------------------------------------------

main() {
	method="" version="${LUMA_VERSION:-}" dry_run=0 yes=0 build=""
	while [ $# -gt 0 ]; do
		case "$1" in
		--appimage) method=appimage ;;
		--tarball) method=tarball ;;
		--source) method=source ;;
		-y | --yes) yes=1 ;;
		--version)
			[ $# -ge 2 ] || die "--version needs a version, such as 0.7.1"
			version=$2
			shift
			;;
		--version=*) version=${1#*=} ;;
		--dry-run) dry_run=1 ;;
		-h | --help)
			usage
			exit 0
			;;
		*) die "Unknown option: $1 (try --help)" ;;
		esac
		shift
	done

	[ "$(uname -s)" = Linux ] || die "Luma runs on Linux only."
	# Prebuilt Luma is for glibc on x86_64 and ARM64. Anything else is built from source.
	prebuilt=1 libc=gnu
	case "$(uname -m)" in
	x86_64 | amd64) arch=x86_64 debarch=amd64 ;;
	aarch64 | arm64) arch=aarch64 debarch=arm64 ;;
	*) arch=$(uname -m) debarch="" prebuilt=0 ;;
	esac
	if ls /lib/ld-musl-* >/dev/null 2>&1; then
		libc=musl prebuilt=0
	fi
	if [ "$prebuilt" = 0 ] && [ "$method" != source ]; then
		if [ "$libc" = musl ]; then
			say "Luma's prebuilt files need glibc and this system uses musl, so Luma will be built from source."
		else
			say "There's no prebuilt Luma for $arch, so it will be built from source."
		fi
		method=source
	fi

	id=$(os_field ID)
	like=" $id $(os_field ID_LIKE) "
	name=$(os_field PRETTY_NAME)
	[ "$id" = nixos ] && die "NixOS can't run Luma's prebuilt packages directly. Try the AppImage with appimage-run: $RELEASES/latest"

	# The native package for this distribution, when there is one.
	native=""
	case "$like" in
	*" arch "* | *" archlinux "*) command -v pacman >/dev/null 2>&1 && native=pacman ;;
	*" debian "* | *" ubuntu "*) command -v apt-get >/dev/null 2>&1 && native=deb ;;
	*" fedora "*)
		# The .rpm is built for Fedora and its spins, where rpm knows %fedora. RHEL and its
		# rebuilds name their packages differently, so they get the tarball or the AppImage.
		case "$(rpm -E %fedora 2>/dev/null)" in
		[0-9]*) command -v dnf >/dev/null 2>&1 && native=rpm ;;
		esac
		;;
	*" suse "* | *" opensuse "*) command -v zypper >/dev/null 2>&1 && native=suse ;;
	esac

	tmp=$(mktemp -d "${TMPDIR:-/tmp}/luma-install.XXXXXX")
	trap 'rm -rf "$tmp"; [ -z "$build" ] || rm -rf "$build"' EXIT
	trap 'exit 130' INT TERM
	chmod 755 "$tmp" # apt reads the .deb as its own sandbox user

	version=${version#v}
	if [ -n "$version" ]; then base="$RELEASES/download/v$version"; else base="$RELEASES/latest/download"; fi
	sums="$tmp/SHA256SUMS"
	fetch "$base/SHA256SUMS" "$sums" ||
		die "Couldn't reach the Luma release${version:+ v$version} on GitHub. Check your connection, or download a package from $RELEASES"

	if [ -z "$method" ]; then
		case "$native" in
		deb) asset=$(asset_matching "^luma_.*_$debarch\\.deb\$") ;;
		rpm) asset=$(asset_matching "^luma-.*\\.$arch\\.rpm\$") ;;
		pacman) asset=$(asset_matching "^luma-.*-$arch\\.pkg\\.tar\\.zst\$") ;;
		*) asset="" ;;
		esac
		if [ -n "$asset" ]; then
			method=$native
		elif [ "$native" = suse ]; then
			method=tarball
		elif has_gui_libs; then
			method=tarball
		else
			method=appimage
		fi
	fi
	case "$method" in
	tarball) asset=$(asset_matching "^luma-.*-$arch-linux\\.tar\\.gz\$") ;;
	appimage) asset=$(asset_matching "^luma-.*-$arch\\.AppImage\$") ;;
	source) asset="" ;;
	esac
	[ -n "$asset" ] || [ "$method" = source ] || die "This release has no $method for $arch. See $RELEASES"

	release=$(sum_names | sed -n 's/^luma-\([0-9][^-]*\)-.*-linux\.tar\.gz$/\1/p' | head -n 1)
	[ -n "$release" ] || [ "$method" != source ] || release=$version
	[ -n "$release" ] || [ "$method" != source ] || die "Couldn't tell which version to build. Add --version X.Y.Z."
	if [ "$method" = source ]; then
		say "Luma $release: ${name:-Linux} ($arch), building it from source"
	else
		say "Luma ${release:-installer}: ${name:-Linux} ($arch), installing $asset"
	fi
	if [ "$dry_run" = 1 ]; then
		say "Dry run: nothing was downloaded or installed."
		exit 0
	fi

	bindir=""
	case "$method" in
	deb) install_deb ;;
	rpm) install_rpm ;;
	pacman) install_pacman ;;
	tarball)
		[ "$native" = suse ] && install_suse_libs
		has_gui_libs || warn "GTK 4.12+ or libadwaita 1.5+ wasn't found, so Luma may not start. The AppImage brings its own: add --appimage."
		install_tarball
		;;
	appimage) install_appimage ;;
	source) install_source ;;
	*) die "Unknown install method: $method" ;;
	esac

	say ""
	say "Luma ${release:+$release }is installed. Open it from your app menu, or run: luma"
	if [ -n "$bindir" ]; then
		case ":$PATH:" in
		*":$bindir:"*) ;;
		*) say "To run 'luma' from a terminal, add $bindir to your PATH (for example in ~/.profile)." ;;
		esac
	fi
	if [ "$method" = source ]; then
		say "To update Luma, run this command again: it builds the new release."
	else
		say "Luma checks for updates once a day. To update by hand, run this command again."
	fi
}

# Everything runs from here, so a download cut short can't run half a script.
main "$@"
