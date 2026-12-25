//! Runs conversions planned by `core::convert`, one file at a time.
//!
//! Every tool writes into a private hidden folder next to where the result
//! goes; finished files are then moved into place under a name that is not
//! taken yet, so nothing that exists is ever overwritten. The folder is
//! removed whatever happens.

use std::{
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use crate::core::convert::{self, Copy, Family, Options, Source, Tool};
use crate::services::document::{self, DocError};

/// Long enough for a feature film; Cancel is always there.
const TIMEOUT: Duration = Duration::from_secs(8 * 3600);
const IMAGE_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone, Debug)]
pub struct Item {
    pub path: PathBuf,
    pub family: Family,
}

#[derive(Debug, Default)]
pub struct Report {
    pub made: Vec<PathBuf>,
    /// File name and why it failed.
    pub failed: Vec<(String, String)>,
    pub cancelled: bool,
}

/// Which tools are installed, looked up once per conversion.
pub fn missing_tool(families: &[Family], to: &convert::Format) -> Option<&'static str> {
    families.iter().filter_map(|&f| convert::route(f, to)).find_map(|t| (!installed(t)).then(|| t.package()))
}

fn installed(t: Tool) -> bool {
    let has = |n: &str| gtk::glib::find_program_in_path(n).is_some();
    match t {
        Tool::Magick => has("magick") || has("convert"),
        Tool::Ffmpeg => has("ffmpeg"),
        Tool::Office => has("soffice"),
        Tool::Pdftoppm => has("pdftoppm"),
    }
}

fn magick() -> Command {
    // ImageMagick 7 is `magick`; 6 only has `convert`.
    Command::new(if gtk::glib::find_program_in_path("magick").is_some() { "magick" } else { "convert" })
}

fn fail(e: DocError) -> String {
    match e {
        DocError::Missing(p) => format!("install {p} to convert this"),
        e => e.to_string(),
    }
}

fn io(e: std::io::Error) -> String {
    e.to_string()
}

/// Convert every item. `progress(fraction, status)` is called as work goes.
pub fn run(
    items: &[Item],
    opts: &Options,
    dest: Option<&Path>,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f64, String) + Sync),
) -> Report {
    let mut report = Report::default();
    let n = items.len().max(1) as f64;
    for (i, item) in items.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            break;
        }
        let name = item.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let status = if items.len() > 1 { format!("{} of {} · {name}", i + 1, items.len()) } else { name.clone() };
        progress(i as f64 / n, status.clone());
        let started = Instant::now();
        let part = |f: f64| {
            let status = match convert::time_left(started.elapsed().as_secs_f64(), f) {
                Some(left) => format!("{left} · {status}"),
                None => status.clone(),
            };
            progress((i as f64 + f.clamp(0.0, 1.0)) / n, status);
        };
        let Some(dir) = dest.map(Path::to_path_buf).or_else(|| item.path.parent().map(Path::to_path_buf)) else {
            continue;
        };
        match one(item, opts, &dir, cancel, &part) {
            Ok(mut made) => report.made.append(&mut made),
            Err(_) if cancel.load(Ordering::Relaxed) => {
                report.cancelled = true;
                break;
            }
            Err(why) => report.failed.push((name, why)),
        }
    }
    progress(1.0, String::new());
    report
}

/// A hidden folder in `dir` for one conversion, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(dir: &Path) -> Result<Self, String> {
        static N: AtomicU32 = AtomicU32::new(0);
        let p = dir.join(format!(".luma-convert-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&p).map_err(|e| format!("can't write to {}: {e}", dir.display()))?;
        Ok(Self(p))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn one(
    item: &Item,
    opts: &Options,
    dir: &Path,
    cancel: &AtomicBool,
    part: &dyn Fn(f64),
) -> Result<Vec<PathBuf>, String> {
    let tool = convert::route(item.family, opts.format).ok_or("can't be converted to this format")?;
    let scratch = Scratch::new(dir)?;
    let (stem, ext) = convert::output_name(&item.path, opts);
    let out = scratch.0.join(format!("out.{ext}"));
    match tool {
        Tool::Magick => image(&item.path, &out, opts, cancel)?,
        Tool::Ffmpeg => media(&item.path, &out, opts, cancel, part)?,
        Tool::Office => {
            let made = document::office_convert(&item.path, &convert::office_filter(ext), &scratch.0, cancel, TIMEOUT)
                .map_err(fail)?;
            let made = made.into_iter().find(|p| p.extension().is_some_and(|x| x == ext)).ok_or("nothing was made")?;
            std::fs::rename(made, &out).map_err(io)?;
        }
        Tool::Pdftoppm => {
            let mut cmd = Command::new("pdftoppm");
            cmd.args(convert::pdftoppm_args(&item.path, &scratch.0.join(&stem), opts));
            check(document::run_lines(cmd, "poppler-utils", cancel, TIMEOUT, 64 * 1024, None))?;
            // One picture per page, named `<stem>-<page>`.
            let mut pages: Vec<PathBuf> =
                std::fs::read_dir(&scratch.0).map_err(io)?.flatten().map(|e| e.path()).collect();
            pages.sort();
            if pages.is_empty() {
                return Err("nothing was made".into());
            }
            let mut placed = Vec::new();
            for p in pages {
                let page_stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let page_ext = p.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                placed.push(place(&p, dir, &page_stem, &page_ext)?);
            }
            return Ok(placed);
        }
    }
    if !out.is_file() {
        return Err("nothing was made".into());
    }
    Ok(vec![place(&out, dir, &stem, ext)?])
}

fn check(r: Result<document::Output, DocError>) -> Result<document::Output, String> {
    let out = r.map_err(fail)?;
    if out.ok { Ok(out) } else { Err(document::first_line(&out.stderr)) }
}

fn size_of(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(u64::MAX)
}

fn magick_once(
    input: &Path,
    out: &Path,
    opts: &Options,
    q: u32,
    scale: Option<u32>,
    cancel: &AtomicBool,
) -> Result<u64, String> {
    let mut cmd = magick();
    cmd.args(convert::magick_args(input, out, opts, q, scale));
    check(document::run_lines(cmd, "ImageMagick", cancel, IMAGE_TIMEOUT, 64 * 1024, None))?;
    Ok(size_of(out))
}

/// An image; with a size limit, the best quality (then the largest size)
/// that fits.
fn image(input: &Path, out: &Path, opts: &Options, cancel: &AtomicBool) -> Result<(), String> {
    let first = magick_once(input, out, opts, opts.quality, None, cancel)?;
    let Some(limit) = opts.max_bytes else { return Ok(()) };
    if first <= limit {
        return Ok(());
    }
    let keep = out.with_extension("best");
    let mut found = false;
    if opts.format.lossy {
        found = largest_fitting(5, opts.quality.saturating_sub(1), limit, out, &keep, |q| {
            magick_once(input, out, opts, q, None, cancel)
        })?;
    }
    if !found {
        // Quality alone can't do it: shrink the picture too.
        let q = opts.quality.min(75);
        found = largest_fitting(1, 99, limit, out, &keep, |pct| magick_once(input, out, opts, q, Some(pct), cancel))?;
    }
    match found {
        true => std::fs::rename(&keep, out).map_err(io),
        false => Err("can't get this picture that small".into()),
    }
}

/// The largest value in `lo..=hi` whose output (written to `out` by
/// `attempt`) is at most `limit` bytes; that output is copied to `keep`.
/// Bigger values must make bigger files.
fn largest_fitting(
    mut lo: u32,
    mut hi: u32,
    limit: u64,
    out: &Path,
    keep: &Path,
    mut attempt: impl FnMut(u32) -> Result<u64, String>,
) -> Result<bool, String> {
    let mut found = false;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        if attempt(mid)? <= limit {
            std::fs::copy(out, keep).map_err(io)?;
            found = true;
            lo = mid + 1;
        } else if mid == lo {
            break;
        } else {
            hi = mid - 1;
        }
    }
    Ok(found)
}

/// Length and codecs of a video or audio file.
fn probe(input: &Path, cancel: &AtomicBool) -> Source {
    let mut cmd = Command::new("ffprobe");
    cmd.args(convert::PROBE_ARGS).arg(input);
    document::run_lines(cmd, "FFmpeg", cancel, Duration::from_secs(60), 256 * 1024, None)
        .map(|out| convert::parse_probe(&out.stdout))
        .unwrap_or_default()
}

fn media(input: &Path, out: &Path, opts: &Options, cancel: &AtomicBool, part: &dyn Fn(f64)) -> Result<(), String> {
    let src = probe(input, cancel);
    if let (Some(bytes), Some(d)) = (opts.max_bytes, src.duration)
        && opts.format.family == Family::Video
        && convert::video_kbps_for(bytes, d, if opts.drop_audio { 0 } else { opts.audio_kbps.min(128) }).is_none()
    {
        return Err("can't get this video that small".into());
    }
    let copy = convert::copyable(input, &src, opts);
    let result = ffmpeg(input, out, opts, src.duration, copy, cancel, part);
    // Some streams can't move to another container after all (broken
    // timestamps, say): encode those files.
    if result.is_err() && copy != Copy::default() && !cancel.load(Ordering::Relaxed) {
        return ffmpeg(input, out, opts, src.duration, Copy::default(), cancel, part);
    }
    result
}

fn ffmpeg(
    input: &Path,
    out: &Path,
    opts: &Options,
    total: Option<f64>,
    copy: Copy,
    cancel: &AtomicBool,
    part: &dyn Fn(f64),
) -> Result<(), String> {
    let done = Arc::new(Mutex::new(0.0f64));
    let d = done.clone();
    let mut cmd = Command::new("ffmpeg");
    cmd.args(convert::ffmpeg_args(input, out, opts, total, copy));
    // Encoding takes every core: let the desktop go first, so it stays smooth.
    // SAFETY: `nice` is a plain system call, safe between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            libc::nice(10);
            Ok(())
        });
    }
    let on_line: document::LineFn = Box::new(move |l| {
        if let Some(t) = convert::ffmpeg_progress(l) {
            *d.lock().unwrap_or_else(|e| e.into_inner()) = t;
        }
    });
    // FFmpeg runs on its own thread; progress is reported from here.
    let finished = AtomicBool::new(false);
    let result = std::thread::scope(|s| {
        let h = s.spawn(|| {
            let r = document::run_lines(cmd, "FFmpeg", cancel, TIMEOUT, 64 * 1024, Some(on_line));
            finished.store(true, Ordering::Relaxed);
            r
        });
        while !finished.load(Ordering::Relaxed) {
            if let Some(t) = total {
                part(*done.lock().unwrap_or_else(|e| e.into_inner()) / t);
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        h.join().unwrap_or_else(|_| Err(DocError::Failed("FFmpeg stopped unexpectedly".into())))
    });
    check(result).map(drop)
}

/// Move `from` into `dir` as `<stem>.<ext>`, or `<stem> 2.<ext>` and so on
/// when that name is taken. Never replaces a file.
fn place(from: &Path, dir: &Path, stem: &str, ext: &str) -> Result<PathBuf, String> {
    for n in 1..10_000 {
        let name = if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} {n}.{ext}") };
        let to = dir.join(name);
        match rename_noreplace(from, &to) {
            Ok(()) => return Ok(to),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("no free file name".into())
}

fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let (f, t) = (
        CString::new(from.as_os_str().as_bytes()).map_err(std::io::Error::other)?,
        CString::new(to.as_os_str().as_bytes()).map_err(std::io::Error::other)?,
    );
    // SAFETY: two valid NUL-terminated paths.
    let r = unsafe { libc::renameat2(libc::AT_FDCWD, f.as_ptr(), libc::AT_FDCWD, t.as_ptr(), libc::RENAME_NOREPLACE) };
    if r == 0 {
        return Ok(());
    }
    let e = std::io::Error::last_os_error();
    if e.raw_os_error() != Some(libc::EINVAL) && e.raw_os_error() != Some(libc::ENOSYS) {
        return Err(e);
    }
    // The file system can't refuse to replace: a hard link fails if the name is taken.
    std::fs::hard_link(from, to)?;
    std::fs::remove_file(from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-tmp/convert").join(name);
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn placing_never_replaces() {
        let d = tmp("place");
        fs::write(d.join("a.png"), "old").unwrap();
        fs::write(d.join("a 2.png"), "old").unwrap();
        let src = d.join("new");
        fs::write(&src, "new").unwrap();
        let to = place(&src, &d, "a", "png").unwrap();
        assert_eq!(to, d.join("a 3.png"));
        assert_eq!(fs::read_to_string(d.join("a.png")).unwrap(), "old");
        assert_eq!(fs::read_to_string(&to).unwrap(), "new");
        assert!(!src.exists());
    }

    #[test]
    fn scratch_folder_goes_away() {
        let d = tmp("scratch");
        let p = {
            let s = Scratch::new(&d).unwrap();
            fs::write(s.0.join("x"), "1").unwrap();
            s.0.clone()
        };
        assert!(!p.exists());
    }

    /// Real conversions, when the tools are installed.
    #[test]
    fn converts_and_shrinks_an_image() {
        if !installed(Tool::Magick) {
            return;
        }
        let d = tmp("image");
        let src = d.join("pic.png");
        let mut cmd = magick();
        cmd.args(["-size", "400x300", "plasma:", &format!("PNG:{}", src.display())]);
        if !cmd.status().is_ok_and(|s| s.success()) {
            return;
        }
        let mut o = Options::new(convert::format("jpg").unwrap());
        o.resize = convert::Resize::Percent(50);
        o.max_bytes = Some(6_000);
        let items = [Item { path: src.clone(), family: Family::Image }];
        let r = run(&items, &o, None, &AtomicBool::new(false), &|_, _| {});
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        assert_eq!(r.made, [d.join("pic.jpg")]);
        assert!(fs::metadata(&r.made[0]).unwrap().len() <= 6_000);
        // Nothing left behind.
        assert_eq!(fs::read_dir(&d).unwrap().count(), 2);
    }

    #[test]
    fn converts_video_to_video_gif_and_audio() {
        if !installed(Tool::Ffmpeg) {
            return;
        }
        let d = tmp("video");
        let src = d.join("clip.mkv");
        let ok = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=25:duration=2"])
            .args(["-f", "lavfi", "-i", "sine=duration=2", "-c:v", "libx264", "-c:a", "aac", "-shortest"])
            .arg(&src)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            return;
        }
        let item = [Item { path: src, family: Family::Video }];
        let seen = Mutex::new(Vec::new());
        for (ext, limit) in [("mp4", Some(150_000)), ("webm", None), ("gif", None), ("mp3", Some(40_000))] {
            let mut o = Options::new(convert::format(ext).unwrap());
            o.resize = convert::Resize::Fit { w: 161, h: 0 };
            o.max_bytes = limit;
            let r = run(&item, &o, None, &AtomicBool::new(false), &|f, _| seen.lock().unwrap().push(f));
            assert!(r.failed.is_empty(), "{ext}: {:?}", r.failed);
            let made = &r.made[0];
            assert_eq!(made, &d.join(format!("clip.{ext}")));
            if let Some(l) = limit {
                assert!(fs::metadata(made).unwrap().len() <= l, "{ext} too big");
            }
        }
        assert_eq!(seen.lock().unwrap().last(), Some(&1.0));
    }

    #[test]
    fn a_new_container_keeps_the_streams() {
        if !installed(Tool::Ffmpeg) {
            return;
        }
        let d = tmp("copy");
        let src = d.join("clip.mkv");
        let ok = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=25:duration=2"])
            .args(["-f", "lavfi", "-i", "sine=duration=2", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"])
            .arg(&src)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            return;
        }
        let packets = |p: &Path| {
            let out = Command::new("ffmpeg")
                .args(["-v", "error", "-i"])
                .arg(p)
                .args(["-map", "0:v", "-c", "copy", "-bsf:v", "h264_mp4toannexb", "-f", "md5", "-"])
                .output()
                .unwrap();
            assert!(out.status.success());
            out.stdout
        };
        let o = Options::new(convert::format("mp4").unwrap());
        let item = [Item { path: src.clone(), family: Family::Video }];
        let r = run(&item, &o, None, &AtomicBool::new(false), &|_, _| {});
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        assert_eq!(probe(&r.made[0], &AtomicBool::new(false)).video, [("h264".into(), "yuv420p".into())]);
        assert_eq!(packets(&src), packets(&r.made[0]), "the picture was encoded again");
    }

    #[test]
    fn converts_a_table_with_libreoffice() {
        if !installed(Tool::Office) {
            return;
        }
        let d = tmp("office");
        let src = d.join("t.csv");
        fs::write(&src, "a,b\n1,2\n").unwrap();
        let mut o = Options::new(convert::format("xlsx").unwrap());
        o.suffix = " (sheet)".into();
        let r = run(&[Item { path: src, family: Family::Sheet }], &o, None, &AtomicBool::new(false), &|_, _| {});
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        assert_eq!(r.made, [d.join("t (sheet).xlsx")]);
        assert!(fs::metadata(&r.made[0]).unwrap().len() > 0);
    }

    #[test]
    fn turns_pdf_pages_into_pictures() {
        if !installed(Tool::Pdftoppm) || !installed(Tool::Magick) {
            return;
        }
        let d = tmp("pdf");
        let src = d.join("doc.pdf");
        let mut cmd = magick();
        cmd.args(["-size", "200x100", "xc:white", "xc:gray", &format!("PDF:{}", src.display())]);
        if !cmd.status().is_ok_and(|s| s.success()) {
            return; // A policy can forbid writing PDFs.
        }
        let o = Options::new(convert::format("png").unwrap());
        let r = run(&[Item { path: src, family: Family::Pdf }], &o, None, &AtomicBool::new(false), &|_, _| {});
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        assert_eq!(r.made, [d.join("doc-1.png"), d.join("doc-2.png")]);
    }
}
