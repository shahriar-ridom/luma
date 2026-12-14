//! Updates from GitHub releases: what counts as newer, which release file
//! fits this installation, checksums and release notes. No I/O here;
//! `services::update` fetches, downloads and installs.

use serde::Deserialize;
use std::{cmp::Ordering, path::PathBuf};

pub const REPO: &str = "shahriar-ridom/luma";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// The running version. Debug builds can pretend to be older
/// (`LUMA_UPDATE_FROM=0.5.0`) to try the update flow.
pub fn current() -> String {
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("LUMA_UPDATE_FROM") {
        return v;
    }
    CURRENT.to_string()
}

/// Distribution packagers can build with `LUMA_UPDATER=off` so updates come
/// only from their repository.
pub fn enabled_at_build() -> bool {
    !matches!(option_env!("LUMA_UPDATER"), Some("off" | "0" | "false" | "no"))
}

/// How this copy of Luma was installed, which decides how it is updated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Install {
    /// A single AppImage file, replaced in place.
    AppImage(PathBuf),
    /// `.deb` through apt (Debian, Ubuntu and their derivatives).
    Deb,
    /// `.rpm` through dnf (Fedora and its derivatives).
    Rpm,
    /// `.pkg.tar.zst` through pacman (Arch and its derivatives).
    Pacman,
    /// The portable tarball, installed under `prefix` (`~/.local`, `/usr/local`).
    Portable { prefix: PathBuf },
    /// Updated some other way; the reason is shown to the user.
    Elsewhere(&'static str),
}

impl Install {
    /// Whether installing asks for an administrator password.
    pub fn needs_admin(&self) -> bool {
        matches!(self, Install::Deb | Install::Rpm | Install::Pacman)
    }

    /// The release file built for this installation, from its name.
    pub fn matches_asset(&self, name: &str, version: &str, arch: &str) -> bool {
        match self {
            Install::AppImage(_) => name == format!("luma-{version}-{arch}.AppImage"),
            Install::Portable { .. } => name == format!("luma-{version}-{arch}-linux.tar.gz"),
            Install::Deb => {
                let deb_arch = match arch {
                    "x86_64" => "amd64",
                    "aarch64" => "arm64",
                    other => other,
                };
                name.starts_with(&format!("luma_{version}-")) && name.ends_with(&format!("_{deb_arch}.deb"))
            }
            Install::Rpm => {
                name.starts_with(&format!("luma-{version}-"))
                    && name.ends_with(&format!(".{arch}.rpm"))
                    && !name.contains("debug")
            }
            Install::Pacman => {
                name.starts_with(&format!("luma-{version}-"))
                    && (name.ends_with(&format!("-{arch}.pkg.tar.zst")) || name.ends_with("-any.pkg.tar.zst"))
            }
            Install::Elsewhere(_) => false,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub body: Option<String>,
    pub html_url: String,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

impl Release {
    /// "0.7.0" for the tag "v0.7.0".
    pub fn version(&self) -> &str {
        self.tag_name.strip_prefix('v').unwrap_or(&self.tag_name)
    }

    pub fn asset_for(&self, install: &Install, arch: &str) -> Option<&Asset> {
        let v = self.version();
        self.assets.iter().find(|a| install.matches_asset(&a.name, v, arch))
    }

    pub fn checksums(&self) -> Option<&Asset> {
        self.assets.iter().find(|a| a.name == "SHA256SUMS")
    }

    /// "14 Dec 2026", or `None` when GitHub gave no usable date.
    pub fn published_day(&self) -> Option<String> {
        let d = self.published_at.as_deref()?.get(..10)?;
        let mut it = d.split('-').map(str::parse::<u32>);
        let (Some(Ok(y)), Some(Ok(m)), Some(Ok(day))) = (it.next(), it.next(), it.next()) else { return None };
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        Some(format!("{day} {} {y}", MONTHS.get(m.checked_sub(1)? as usize)?))
    }
}

/// A parsed `X.Y.Z[-pre]` version, compared by semver precedence.
#[derive(Debug, PartialEq, Eq)]
pub struct Version {
    core: [u64; 3],
    pre: Vec<String>,
}

impl Version {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().trim_start_matches('v');
        let s = s.split('+').next()?; // build metadata never counts
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, p.split('.').map(str::to_string).collect()),
            None => (s, Vec::new()),
        };
        let mut nums = core.split('.').map(|n| n.parse::<u64>().ok());
        let v = [nums.next()??, nums.next()??, nums.next()??];
        if nums.next().is_some() {
            return None;
        }
        Some(Version { core: v, pre })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core.cmp(&other.core).then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater, // 1.0.0 > 1.0.0-rc.1
            (false, true) => Ordering::Less,
            (false, false) => {
                for (a, b) in self.pre.iter().zip(&other.pre) {
                    let o = match (a.parse::<u64>(), b.parse::<u64>()) {
                        (Ok(x), Ok(y)) => x.cmp(&y),
                        (Ok(_), Err(_)) => Ordering::Less,
                        (Err(_), Ok(_)) => Ordering::Greater,
                        (Err(_), Err(_)) => a.cmp(b),
                    };
                    if o != Ordering::Equal {
                        return o;
                    }
                }
                self.pre.len().cmp(&other.pre.len())
            }
        })
    }
}

/// Whether `candidate` is a newer version than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (Version::parse(candidate), Version::parse(current)) {
        (Some(c), Some(cur)) => c > cur,
        _ => false,
    }
}

/// The expected SHA-256 (lowercase hex) of `file` in a `sha256sum` listing.
pub fn checksum_for(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, name) = line.split_once(char::is_whitespace)?;
        let name = name.trim_start().trim_start_matches('*');
        let name = name.strip_prefix("./").unwrap_or(name);
        (name == file && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

// ---- Without GitHub's API ----------------------------------------------------
// The API allows 60 requests an hour per address, which a shared address (an
// office, a university, carrier NAT) can use up. The release pages themselves
// are not limited, so the same facts are read from them instead.

/// The tag from where `releases/latest` redirects: `…/releases/tag/v0.7.0`.
pub fn tag_from_location(location: &str) -> Option<String> {
    let tag = location.split("/releases/tag/").nth(1)?.split(['?', '#']).next()?;
    (!tag.is_empty() && !tag.contains('/')).then(|| tag.to_string())
}

/// Release files linked from the `releases/expanded_assets/<tag>` page.
pub fn assets_from_html(html: &str, tag: &str) -> Vec<Asset> {
    let marker = format!("/{REPO}/releases/download/{tag}/");
    let mut out: Vec<Asset> = Vec::new();
    for part in html.split("href=\"").skip(1) {
        let Some(href) = part.split('"').next() else { continue };
        let Some(name) = href.strip_prefix(&marker) else { continue };
        let plain = |c: char| c.is_ascii_alphanumeric() || "._-+~".contains(c);
        if name.is_empty() || !name.chars().all(plain) || out.iter().any(|a| a.name == name) {
            continue;
        }
        out.push(Asset { name: name.to_string(), browser_download_url: format!("https://github.com{href}"), size: 0 });
    }
    out
}

/// The `## [version] - date` section of CHANGELOG.md (what the release
/// workflow publishes as notes), and its date as an RFC 3339 day.
pub fn changelog_section(md: &str, version: &str) -> Option<(String, Option<String>)> {
    let head = format!("## [{version}]");
    let mut lines = md.lines();
    let first = lines.by_ref().find(|l| l.starts_with(&head))?;
    let date = first[head.len()..]
        .trim_start_matches([' ', '-', '–'])
        .get(..10)
        .filter(|d| d.len() == 10 && d.as_bytes()[4] == b'-' && d.as_bytes()[7] == b'-')
        .map(|d| format!("{d}T00:00:00Z"));
    let body: Vec<&str> = lines.take_while(|l| !l.starts_with("## [")).collect();
    Some((body.join("\n").trim().to_string(), date))
}

/// Release notes (GitHub Markdown) as Pango markup for a label: headings in
/// bold, bullets, **bold**, `code` and links reduced to their text.
pub fn notes_markup(md: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut blank = false;
    for raw in md.lines() {
        let line = raw.trim_end();
        let t = line.trim_start();
        if t.is_empty() {
            blank = !out.is_empty();
            continue;
        }
        if t.starts_with("<!--") || t.starts_with("```") {
            continue;
        }
        if blank {
            out.push(String::new());
            blank = false;
        }
        if let Some(h) = t.strip_prefix('#') {
            out.push(format!("<b>{}</b>", inline(h.trim_start_matches('#').trim())));
        } else if let Some(item) =
            t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).or_else(|| t.strip_prefix("+ "))
        {
            let indent = if line.len() - t.len() >= 2 { "    " } else { "" };
            out.push(format!("{indent}•  {}", inline(item)));
        } else {
            out.push(inline(t));
        }
    }
    out.join("\n")
}

/// Inline Markdown on one line, escaped for Pango.
fn inline(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    let mut bold = false;
    let mut code = false;
    while let Some(c) = rest.chars().next() {
        if !code && rest.starts_with("**") {
            out.push_str(if bold { "</b>" } else { "<b>" });
            bold = !bold;
            rest = &rest[2..];
        } else if c == '`' {
            out.push_str(if code { "</tt>" } else { "<tt>" });
            code = !code;
            rest = &rest[1..];
        } else if !code && c == '[' {
            // [text](url) becomes text.
            match rest.find("](").and_then(|m| rest[m..].find(')').map(|e| (m, m + e))) {
                Some((mid, end)) => {
                    out.push_str(&escape(&rest[1..mid]));
                    rest = &rest[end + 1..];
                }
                None => {
                    out.push('[');
                    rest = &rest[1..];
                }
            }
        } else {
            out.push_str(&escape(&rest[..c.len_utf8()]));
            rest = &rest[c.len_utf8()..];
        }
    }
    if code {
        out.push_str("</tt>");
    }
    if bold {
        out.push_str("</b>");
    }
    out
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_semver() {
        assert!(is_newer("v0.7.0", "0.6.0"));
        assert!(is_newer("0.6.1", "0.6.0"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("v0.6.0", "0.6.0"));
        assert!(!is_newer("0.5.9", "0.6.0"));
        assert!(is_newer("0.7.0", "0.7.0-rc.2"));
        assert!(!is_newer("0.7.0-rc.2", "0.7.0"));
        assert!(is_newer("0.7.0-rc.10", "0.7.0-rc.2"));
        assert!(is_newer("0.7.0-rc.1", "0.7.0-beta.3"));
        assert!(is_newer("0.7.0-rc.1.1", "0.7.0-rc.1"));
        assert!(!is_newer("0.7.0+build5", "0.7.0"));
        assert!(!is_newer("nightly", "0.6.0"));
        assert!(!is_newer("0.7", "0.6.0"));
    }

    #[test]
    fn every_release_package_is_found() {
        // The names the release workflow uploads.
        let names = [
            "luma-0.7.0-x86_64.AppImage",
            "luma-0.7.0-aarch64.AppImage",
            "luma-0.7.0-x86_64-linux.tar.gz",
            "luma-0.7.0-aarch64-linux.tar.gz",
            "luma_0.7.0-1_amd64.deb",
            "luma_0.7.0-1_arm64.deb",
            "luma-0.7.0-1.fc43.x86_64.rpm",
            "luma-debuginfo-0.7.0-1.fc43.x86_64.rpm",
            "luma-0.7.0-1-x86_64.pkg.tar.zst",
            "luma-debug-0.7.0-1-x86_64.pkg.tar.zst",
            "SHA256SUMS",
        ];
        let rel = Release {
            tag_name: "v0.7.0".into(),
            body: None,
            html_url: String::new(),
            published_at: Some("2026-12-14T09:30:00Z".into()),
            draft: false,
            prerelease: false,
            assets: names
                .iter()
                .map(|n| Asset { name: n.to_string(), browser_download_url: String::new(), size: 1 })
                .collect(),
        };
        let pick = |i: Install, arch: &str| rel.asset_for(&i, arch).map(|a| a.name.as_str());
        assert_eq!(pick(Install::AppImage("/x".into()), "x86_64"), Some("luma-0.7.0-x86_64.AppImage"));
        assert_eq!(pick(Install::AppImage("/x".into()), "aarch64"), Some("luma-0.7.0-aarch64.AppImage"));
        let portable = || Install::Portable { prefix: "/usr/local".into() };
        assert_eq!(pick(portable(), "aarch64"), Some("luma-0.7.0-aarch64-linux.tar.gz"));
        assert_eq!(pick(Install::Deb, "x86_64"), Some("luma_0.7.0-1_amd64.deb"));
        assert_eq!(pick(Install::Deb, "aarch64"), Some("luma_0.7.0-1_arm64.deb"));
        assert_eq!(pick(Install::Rpm, "x86_64"), Some("luma-0.7.0-1.fc43.x86_64.rpm"));
        assert_eq!(pick(Install::Rpm, "aarch64"), None);
        assert_eq!(pick(Install::Pacman, "x86_64"), Some("luma-0.7.0-1-x86_64.pkg.tar.zst"));
        assert_eq!(pick(Install::Elsewhere("Flatpak"), "x86_64"), None);
        assert_eq!(rel.checksums().map(|a| a.name.as_str()), Some("SHA256SUMS"));
        assert_eq!(rel.published_day().as_deref(), Some("14 Dec 2026"));
    }

    #[test]
    fn checksums_are_read_from_sha256sum_output() {
        let a = "a".repeat(64);
        let b = "B".repeat(64);
        let sums = format!("{a}  luma_0.7.0-1_amd64.deb\n{b} *luma-0.7.0-x86_64.AppImage\nbad  short.txt\n");
        assert_eq!(checksum_for(&sums, "luma_0.7.0-1_amd64.deb"), Some(a));
        assert_eq!(checksum_for(&sums, "luma-0.7.0-x86_64.AppImage"), Some("b".repeat(64)));
        assert_eq!(checksum_for(&sums, "short.txt"), None);
        assert_eq!(checksum_for(&sums, "missing"), None);
    }

    #[test]
    fn release_notes_become_safe_markup() {
        let md = "### Added\n\n- **Updates**: Luma updates itself <fast>\n  - see [docs](https://x/y) & `luma --help`\n\nPlain line";
        assert_eq!(
            notes_markup(md),
            "<b>Added</b>\n\n•  <b>Updates</b>: Luma updates itself &lt;fast&gt;\n    •  see docs &amp; <tt>luma --help</tt>\n\nPlain line"
        );
        // Unbalanced markers never leave an open tag.
        assert_eq!(notes_markup("**open `code"), "<b>open <tt>code</tt></b>");
    }

    #[test]
    fn release_pages_give_the_same_facts() {
        assert_eq!(
            tag_from_location("https://github.com/shahriar-ridom/luma/releases/tag/v0.7.0").as_deref(),
            Some("v0.7.0")
        );
        assert_eq!(tag_from_location("https://github.com/shahriar-ridom/luma/releases"), None);
        let html = r#"<a href="/shahriar-ridom/luma/releases/download/v0.7.0/luma_0.7.0-1_amd64.deb" rel="nofollow">
            <a href="/shahriar-ridom/luma/releases/download/v0.7.0/SHA256SUMS">
            <a href="/shahriar-ridom/luma/releases/download/v0.7.0/SHA256SUMS">
            <a href="/someone/else/releases/download/v0.7.0/evil.deb">
            <a href="/shahriar-ridom/luma/releases/download/v0.7.0/../x">
            <a href="/shahriar-ridom/luma/archive/refs/tags/v0.7.0.tar.gz">"#;
        let assets = assets_from_html(html, "v0.7.0");
        let names: Vec<&str> = assets.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["luma_0.7.0-1_amd64.deb", "SHA256SUMS"]);
        assert_eq!(
            assets[0].browser_download_url,
            "https://github.com/shahriar-ridom/luma/releases/download/v0.7.0/luma_0.7.0-1_amd64.deb"
        );
        let md = "# Changelog\n\n## [Unreleased]\n\n- later\n\n## [0.7.0] - 2026-12-20\n\n### Added\n- Updates\n\n## [0.6.0] - 2026-12-13\n- old\n";
        let (notes, date) = changelog_section(md, "0.7.0").unwrap();
        assert_eq!(notes, "### Added\n- Updates");
        assert_eq!(date.as_deref(), Some("2026-12-20T00:00:00Z"));
        assert_eq!(changelog_section(md, "0.8.0"), None);
    }

    #[test]
    fn github_release_json_parses() {
        let json = r#"{"tag_name":"v0.7.0","name":"Luma 0.7.0","body":"notes","html_url":"https://github.com/x",
            "draft":false,"prerelease":false,"published_at":"2026-12-14T09:30:00Z",
            "assets":[{"name":"SHA256SUMS","browser_download_url":"https://github.com/s","size":400,"extra":1}]}"#;
        let r: Release = serde_json::from_str(json).unwrap();
        assert_eq!(r.version(), "0.7.0");
        assert_eq!(r.assets.len(), 1);
    }
}
