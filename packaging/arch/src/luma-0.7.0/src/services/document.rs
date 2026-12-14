//! Document previews: PDF pages drawn by poppler-utils (`pdfinfo`,
//! `pdftoppm`), office documents turned into PDF by LibreOffice, and a plain
//! text fallback for DOCX/ODT when LibreOffice is not installed.
//!
//! Every tool runs in its own session with a time limit and can be cancelled;
//! a cancelled or timed-out tool is killed with everything it started.
//! LibreOffice runs with its own profile under Luma's cache, so it never
//! touches (or waits on) the user's running LibreOffice, and that profile has
//! macros and links to other documents turned off.

use std::{
    io::Read,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// Pages beyond this are not shown (Open shows the rest).
pub const MAX_PAGES: u32 = 300;
/// Converted documents kept in the cache.
const KEEP_CONVERTED: usize = 40;
const PAGE_TIMEOUT: Duration = Duration::from_secs(20);
const CONVERT_TIMEOUT: Duration = Duration::from_secs(90);
/// Largest page picture (encoded) and document text read from a tool.
const PAGE_CAP: u64 = 96 * 1024 * 1024;
const TEXT_CAP: u64 = 16 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum DocError {
    /// The tool that draws this kind of document is not installed.
    #[error("install {0} to preview this document")]
    Missing(&'static str),
    #[error("this document is password protected")]
    Locked,
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Failed(String),
}

/// Page count and the size of the first `MAX_PAGES` pages, in points, as shown
/// (a page rotated by 90° reports its width and height swapped).
#[derive(Debug, Clone, PartialEq)]
pub struct PdfInfo {
    pub pages: u32,
    pub sizes: Vec<(f64, f64)>,
}

const OFFICE: &[&str] = &[
    "application/vnd.oasis.opendocument.text",
    "application/vnd.oasis.opendocument.text-template",
    "application/vnd.oasis.opendocument.spreadsheet",
    "application/vnd.oasis.opendocument.spreadsheet-template",
    "application/vnd.oasis.opendocument.presentation",
    "application/vnd.oasis.opendocument.presentation-template",
    "application/vnd.oasis.opendocument.graphics",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    "application/msword",
    "application/vnd.ms-excel",
    "application/vnd.ms-powerpoint",
    "application/rtf",
    "text/rtf",
];

pub fn is_pdf(ct: &str) -> bool {
    ct == "application/pdf"
}

/// Documents LibreOffice can turn into PDF for a preview.
pub fn is_office(ct: &str) -> bool {
    OFFICE.contains(&ct)
}

/// Slides are landscape, so their preview opens wide.
pub fn is_presentation(ct: &str) -> bool {
    ct.contains("presentation") || ct == "application/vnd.ms-powerpoint"
}

pub(crate) struct Output {
    pub stdout: Vec<u8>,
    pub stderr: String,
    pub ok: bool,
}

/// Called with each line of a tool's output instead of keeping it.
pub(crate) type LineFn = Box<dyn FnMut(&str) + Send>;

/// Run `cmd` in its own session (no controlling terminal, its own process
/// group), keeping at most `cap` bytes of its output. `missing` names the
/// package to install when the program is not found.
fn run(
    cmd: Command,
    missing: &'static str,
    cancel: &AtomicBool,
    timeout: Duration,
    cap: u64,
) -> Result<Output, DocError> {
    run_lines(cmd, missing, cancel, timeout, cap, None)
}

/// `run`, handing each line of standard output to `on_line` as it comes
/// (for progress) instead of keeping it.
pub(crate) fn run_lines(
    mut cmd: Command,
    missing: &'static str,
    cancel: &AtomicBool,
    timeout: Duration,
    cap: u64,
    on_line: Option<LineFn>,
) -> Result<Output, DocError> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // SAFETY: only `setsid`, which is async-signal-safe, runs between fork and exec.
    unsafe {
        cmd.pre_exec(|| nix::unistd::setsid().map(drop).map_err(std::io::Error::from));
    }
    let mut child = cmd.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => DocError::Missing(missing),
        _ => DocError::Failed(e.to_string()),
    })?;
    let (mut out, mut err) = (child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
    let out_reader = std::thread::spawn(move || {
        let mut v = Vec::new();
        if let Some(mut f) = on_line {
            use std::io::BufRead;
            for line in std::io::BufReader::new(&mut out).lines() {
                let Ok(line) = line else { break };
                f(&line);
            }
            return v;
        }
        let _ = (&mut out).take(cap).read_to_end(&mut v);
        // Keep draining past the cap so the tool never blocks on a full pipe.
        let _ = std::io::copy(&mut out, &mut std::io::sink());
        v
    });
    let err_reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = (&mut err).take(64 * 1024).read_to_string(&mut s);
        let _ = std::io::copy(&mut err, &mut std::io::sink());
        s
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = out_reader.join().unwrap_or_default();
                let stderr = err_reader.join().unwrap_or_default();
                return Ok(Output { stdout, stderr, ok: status.success() });
            }
            Ok(None) if cancel.load(Ordering::Relaxed) || start.elapsed() > timeout => {
                // The whole group: LibreOffice's launcher starts the real program as a child.
                // SAFETY: a plain system call; the child leads its own group (setsid above).
                unsafe {
                    libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
                }
                let _ = child.wait();
                return Err(if cancel.load(Ordering::Relaxed) {
                    DocError::Cancelled
                } else {
                    DocError::Failed("the preview took too long".into())
                });
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => return Err(DocError::Failed(e.to_string())),
        }
    }
}

pub(crate) fn first_line(s: &str) -> String {
    s.lines().find(|l| !l.trim().is_empty()).unwrap_or("the preview failed").trim().to_string()
}

fn poppler_error(stderr: &str) -> DocError {
    if stderr.to_lowercase().contains("password") { DocError::Locked } else { DocError::Failed(first_line(stderr)) }
}

/// `pdfinfo -f 1 -l N` output: `Pages:`, then `Page    1 size: 595 x 842 pts (A4)`
/// and `Page    1 rot:  90` for every page asked for.
fn parse_pdfinfo(text: &str) -> Option<PdfInfo> {
    let mut pages = None;
    let mut sizes: Vec<(f64, f64)> = Vec::new();
    for line in text.lines() {
        if let Some(n) = line.strip_prefix("Pages:") {
            pages = n.trim().parse().ok();
        } else if let Some(rest) = line.strip_prefix("Page ") {
            let mut it = rest.split_whitespace();
            let _index = it.next();
            match it.next() {
                Some("size:") => {
                    let w = it.next().and_then(|v| v.parse().ok());
                    let _x = it.next();
                    let h = it.next().and_then(|v| v.parse().ok());
                    if let (Some(w), Some(h)) = (w, h) {
                        sizes.push((w, h));
                    }
                }
                Some("rot:") => {
                    let rot: i64 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                    if rot.rem_euclid(180) == 90
                        && let Some(last) = sizes.last_mut()
                    {
                        *last = (last.1, last.0);
                    }
                }
                _ => {}
            }
        }
    }
    let pages: u32 = pages?;
    sizes.retain(|&(w, h)| w > 0.0 && h > 0.0);
    sizes.truncate(pages.min(MAX_PAGES) as usize);
    (pages > 0 && !sizes.is_empty()).then_some(PdfInfo { pages, sizes })
}

pub fn pdf_info(path: &Path, cancel: &AtomicBool) -> Result<PdfInfo, DocError> {
    let mut cmd = Command::new("pdfinfo");
    cmd.args(["-f", "1", "-l", &MAX_PAGES.to_string()]).arg(path);
    let out = run(cmd, "poppler-utils", cancel, PAGE_TIMEOUT, 1024 * 1024)?;
    if !out.ok {
        return Err(poppler_error(&out.stderr));
    }
    parse_pdfinfo(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| DocError::Failed("no pages".into()))
}

/// Draw page `page` (from 1) `width` pixels wide, as PNG.
pub fn render_page(path: &Path, page: u32, width: i32, cancel: &AtomicBool) -> Result<Vec<u8>, DocError> {
    let (page, width) = (page.to_string(), width.to_string());
    let mut cmd = Command::new("pdftoppm");
    cmd.args(["-png", "-singlefile", "-f", &page, "-l", &page, "-scale-to-x", &width, "-scale-to-y", "-1"]).arg(path);
    let out = run(cmd, "poppler-utils", cancel, PAGE_TIMEOUT, PAGE_CAP)?;
    if !out.ok || out.stdout.is_empty() {
        return Err(poppler_error(&out.stderr));
    }
    Ok(out.stdout)
}

fn cache_root() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("luma")
}

/// LibreOffice settings for the preview profile: no macros at all (level 3
/// only runs macros from trusted locations, and there are none), and no
/// loading of other documents or pictures a document links to.
const PROFILE_SETTINGS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<oor:items xmlns:oor="http://openoffice.org/2001/registry" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="MacroSecurityLevel" oor:op="fuse"><value>3</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="DisableMacrosExecution" oor:op="fuse"><value>true</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="BlockUntrustedRefererLinks" oor:op="fuse"><value>true</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Misc"><prop oor:name="FirstRun" oor:op="fuse"><value>false</value></prop></item>
</oor:items>
"#;

fn prepare_profile(dir: &Path) -> std::io::Result<()> {
    let user = dir.join("user");
    std::fs::create_dir_all(&user)?;
    std::fs::write(user.join("registrymodifications.xcu"), PROFILE_SETTINGS)?;
    // Only this process uses the profile (conversions take turns), so a lock
    // left by a killed conversion is stale.
    let _ = std::fs::remove_file(user.join(".lock"));
    Ok(())
}

/// A cache name for this version of the file.
fn cache_key(path: &Path) -> Option<String> {
    use std::{hash::Hasher, os::unix::fs::MetadataExt};
    let m = std::fs::metadata(path).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    h.write(path.as_os_str().as_encoded_bytes());
    h.write_i64(m.mtime());
    h.write_i64(m.mtime_nsec());
    h.write_u64(m.size());
    Some(format!("{:016x}", h.finish()))
}

/// Keep only the `keep` most recently made PDFs in `dir`.
fn prune(dir: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut pdfs: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "pdf"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    pdfs.sort_by_key(|p| std::cmp::Reverse(p.0));
    for (_, p) in pdfs.into_iter().skip(keep) {
        let _ = std::fs::remove_file(p);
    }
}

/// Turn an office document into a PDF in Luma's cache (once per version of
/// the file) and return its path.
pub fn office_to_pdf(path: &Path, cancel: &AtomicBool) -> Result<PathBuf, DocError> {
    let root = cache_root();
    let docs = root.join("documents");
    let key = cache_key(path).ok_or_else(|| DocError::Failed("can't read the file".into()))?;
    let pdf = docs.join(format!("{key}.pdf"));
    if pdf.is_file() {
        return Ok(pdf);
    }
    // LibreOffice names its output after the input, so each conversion gets its own folder.
    let out_dir = docs.join(format!("{key}.tmp"));
    let _ = std::fs::remove_dir_all(&out_dir);
    let result = std::fs::create_dir_all(&out_dir)
        .map_err(|e| DocError::Failed(e.to_string()))
        .and_then(|()| office_convert(path, "pdf", &out_dir, cancel, CONVERT_TIMEOUT))
        .and_then(|made| match made.into_iter().find(|p| p.extension().is_some_and(|x| x == "pdf")) {
            Some(made) if !pdf.is_file() => std::fs::rename(made, &pdf).map_err(|e| DocError::Failed(e.to_string())),
            _ => Ok(()),
        });
    let _ = std::fs::remove_dir_all(&out_dir);
    result?;
    prune(&docs, KEEP_CONVERTED);
    if pdf.is_file() { Ok(pdf) } else { Err(DocError::Failed("LibreOffice could not read this document".into())) }
}

/// Convert `path` with LibreOffice (`filter` as for `--convert-to`) into the
/// empty folder `out_dir`, in Luma's own locked-down profile. Returns what it made.
pub fn office_convert(
    path: &Path,
    filter: &str,
    out_dir: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<Vec<PathBuf>, DocError> {
    // One LibreOffice at a time: they share the profile.
    static BUSY: Mutex<()> = Mutex::new(());
    let _turn = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    if cancel.load(Ordering::Relaxed) {
        return Err(DocError::Cancelled);
    }
    let profile = cache_root().join("office-profile");
    prepare_profile(&profile).map_err(|e| DocError::Failed(e.to_string()))?;
    let mut profile_url = String::from("-env:UserInstallation=file://");
    profile_url.push_str(&file_url_path(&profile));
    let mut cmd = Command::new("soffice");
    cmd.arg(profile_url)
        .args(["--headless", "--norestore", "--nolockcheck", "--nodefault", "--convert-to", filter, "--outdir"])
        .arg(out_dir)
        .arg(path);
    let out = run(cmd, "LibreOffice", cancel, timeout, 64 * 1024)?;
    let made: Vec<PathBuf> =
        std::fs::read_dir(out_dir).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    if made.is_empty() {
        return Err(DocError::Failed(first_line(if out.stderr.trim().is_empty() {
            "LibreOffice could not read this document"
        } else {
            &out.stderr
        })));
    }
    Ok(made)
}

/// Percent-encode a local path for a `file://` URL.
fn file_url_path(path: &Path) -> String {
    let mut s = String::new();
    for &b in path.as_os_str().as_encoded_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

/// The readable text of a DOCX or ODT, for when LibreOffice is not installed.
pub fn office_text(path: &Path, ct: &str, cancel: &AtomicBool) -> Result<String, DocError> {
    let entry = match ct {
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "word/document.xml",
        "application/vnd.oasis.opendocument.text" | "application/vnd.oasis.opendocument.text-template" => "content.xml",
        _ => return Err(DocError::Missing("LibreOffice")),
    };
    let mut cmd = Command::new("bsdtar");
    cmd.arg("-xOf").arg(path).arg(entry);
    let out = run(cmd, "libarchive-tools", cancel, PAGE_TIMEOUT, TEXT_CAP)?;
    if !out.ok {
        return Err(DocError::Failed(first_line(&out.stderr)));
    }
    Ok(xml_text(&String::from_utf8_lossy(&out.stdout)))
}

/// Text of a WordprocessingML or OpenDocument body: a line per paragraph,
/// tabs and line breaks kept, markup dropped, entities decoded.
fn xml_text(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        decode_entities(&rest[..lt], &mut out);
        let Some(gt) = rest[lt..].find('>') else { break };
        let tag = &rest[lt + 1..lt + gt];
        rest = &rest[lt + gt + 1..];
        let name = tag.trim_start_matches('/').split([' ', '/', '\t', '\n']).next().unwrap_or("");
        match name {
            "w:p" | "text:p" | "text:h" if tag.starts_with('/') || tag.ends_with('/') => out.push('\n'),
            "w:tab" | "text:tab" if !tag.starts_with('/') => out.push('\t'),
            "w:br" | "w:cr" | "text:line-break" if !tag.starts_with('/') => out.push('\n'),
            "text:s" if !tag.starts_with('/') => out.push(' '),
            // Deleted text in tracked changes, and field instructions, are not shown.
            "w:delText" | "w:instrText" if !tag.starts_with('/') && !tag.ends_with('/') => {
                let close = format!("</{name}>");
                rest = rest.find(&close).map_or("", |i| &rest[i + close.len()..]);
            }
            _ => {}
        }
    }
    let trimmed: Vec<&str> = out.lines().map(str::trim_end).collect();
    trimmed.join("\n").trim().to_string()
}

fn decode_entities(s: &str, out: &mut String) {
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let Some(semi) = rest.find(';').filter(|&i| i <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..semi];
        let c = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix("#x")
                .or_else(|| ent.strip_prefix("#X"))
                .map(|h| u32::from_str_radix(h, 16))
                .or_else(|| ent.strip_prefix('#').map(str::parse))
                .and_then(Result::ok)
                .and_then(char::from_u32),
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdfinfo_gives_pages_and_sizes_as_shown() {
        let text = "Title:          Report\nPages:          3\nPage    1 size: 595.276 x 841.89 pts (A4)\n\
                    Page    1 rot:  0\nPage    2 size: 595.276 x 841.89 pts (A4)\nPage    2 rot:  90\n\
                    Page    3 size: 612 x 792 pts (letter)\nPage    3 rot:  0\n";
        let info = parse_pdfinfo(text).unwrap();
        assert_eq!(info.pages, 3);
        assert_eq!(info.sizes, [(595.276, 841.89), (841.89, 595.276), (612.0, 792.0)]);
        assert_eq!(parse_pdfinfo("Pages: 0\n"), None);
        assert_eq!(parse_pdfinfo("garbage"), None);
    }

    #[test]
    fn office_kinds() {
        assert!(is_office("application/vnd.openxmlformats-officedocument.wordprocessingml.document"));
        assert!(is_office("application/vnd.oasis.opendocument.spreadsheet"));
        assert!(!is_office("application/pdf"));
        assert!(is_presentation("application/vnd.oasis.opendocument.presentation"));
        assert!(is_presentation("application/vnd.ms-powerpoint"));
        assert!(!is_presentation("application/msword"));
    }

    #[test]
    fn word_and_writer_text_keeps_paragraphs_tabs_and_entities() {
        let docx = r#"<w:document><w:body><w:p><w:r><w:t>Quarterly report</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">Revenue &amp; costs </w:t></w:r><w:r><w:delText>gone</w:delText></w:r><w:r><w:tab/><w:t>&#x2192; &#233;</w:t></w:r><w:r><w:br/><w:t>next</w:t></w:r></w:p><w:p/></w:body></w:document>"#;
        assert_eq!(xml_text(docx), "Quarterly report\nRevenue & costs \t→ é\nnext");
        let odt = r#"<office:text><text:h text:outline-level="1">Title</text:h><text:p>a<text:s/>b<text:tab/>c &lt;d&gt; &bogus; &</text:p></office:text>"#;
        assert_eq!(xml_text(odt), "Title\na b\tc <d> &bogus; &");
    }

    #[test]
    fn profile_paths_are_url_encoded() {
        assert_eq!(file_url_path(Path::new("/home/a b/.cache/luma")), "/home/a%20b/.cache/luma");
        assert_eq!(file_url_path(Path::new("/x/ü")), "/x/%C3%BC");
    }
}
