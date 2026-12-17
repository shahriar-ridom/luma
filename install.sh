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
#
# Every download is checked against the release's SHA256SUMS before it is installed. Packages
# ask for your password once (sudo or doas); the tarball and AppImage install for your user only.
# Running it again updates Luma to the latest release.
#
# Options (when piping, pass them after `sh -s --`, for example `... | sh -s -- --appimage`):
#   --appimage         install the AppImage instead of a package
#   --tarball          install the portable tarball instead of a package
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
	# The tarball uses the system's libraries. Name any that are missing, so they can be added.
	if command -v ldd >/dev/null 2>&1; then
		missing=$(ldd "$prefix/bin/luma" 2>/dev/null | sed -n 's/^[[:space:]]*\([^[:space:]]*\) => not found.*/\1/p' | tr '\n' ' ' | sed 's/ $//')
		if [ -n "$missing" ]; then
			warn "Luma needs these libraries, which aren't installed: $missing"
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

# --- main ------------------------------------------------------------------------------------

main() {
	method="" version="${LUMA_VERSION:-}" dry_run=0
	while [ $# -gt 0 ]; do
		case "$1" in
		--appimage) method=appimage ;;
		--tarball) method=tarball ;;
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
	case "$(uname -m)" in
	x86_64 | amd64) arch=x86_64 debarch=amd64 ;;
	aarch64 | arm64) arch=aarch64 debarch=arm64 ;;
	*) die "Luma has builds for x86_64 and ARM64 (aarch64), not $(uname -m)." ;;
	esac
	if ls /lib/ld-musl-* >/dev/null 2>&1; then
		die "Luma's builds need glibc, and this system uses musl (Alpine and similar). See $RELEASES/latest"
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
	trap 'rm -rf "$tmp"' EXIT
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
	esac
	[ -n "$asset" ] || die "This release has no $method for $arch. See $RELEASES"

	release=$(sum_names | sed -n 's/^luma-\([0-9][^-]*\)-.*-linux\.tar\.gz$/\1/p' | head -n 1)
	say "Luma ${release:-installer}: ${name:-Linux} ($arch), installing $asset"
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
	say "Luma checks for updates once a day. To update by hand, run this command again."
}

# Everything runs from here, so a download cut short can't run half a script.
main "$@"
