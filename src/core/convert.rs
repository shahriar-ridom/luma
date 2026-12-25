//! File conversion: which formats a file can become, the options a
//! conversion takes, and the exact argument lists for the tools that do the
//! work (FFmpeg, ImageMagick, LibreOffice, poppler). Nothing here runs a
//! program or touches the file system; `services::convert` does that.

use std::path::Path;

/// What a file is, as far as conversion goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Image,
    Video,
    Audio,
    Text,
    Sheet,
    Slides,
    Pdf,
}

/// The program that makes a format from a family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Magick,
    Ffmpeg,
    Office,
    Pdftoppm,
}

impl Tool {
    /// The package to install when the tool is missing.
    pub fn package(self) -> &'static str {
        match self {
            Tool::Magick => "ImageMagick",
            Tool::Ffmpeg => "FFmpeg",
            Tool::Office => "LibreOffice",
            Tool::Pdftoppm => "poppler-utils",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    /// File extension, also the format's id.
    pub ext: &'static str,
    pub label: &'static str,
    /// A word or two on what it is good for.
    pub note: &'static str,
    /// What the output is.
    pub family: Family,
    /// Quality trades against size.
    pub lossy: bool,
}

const fn f(ext: &'static str, label: &'static str, note: &'static str, family: Family, lossy: bool) -> Format {
    Format { ext, label, note, family, lossy }
}

/// Every output format, most useful first within each family.
pub const FORMATS: &[Format] = &[
    f("png", "PNG", "Lossless", Family::Image, false),
    f("jpg", "JPEG", "Photos", Family::Image, true),
    f("webp", "WebP", "Small, web", Family::Image, true),
    f("avif", "AVIF", "Smallest", Family::Image, true),
    f("gif", "GIF", "Animation", Family::Image, false),
    f("tiff", "TIFF", "Print", Family::Image, false),
    f("bmp", "BMP", "Bitmap", Family::Image, false),
    f("ico", "ICO", "Icon", Family::Image, false),
    f("mp4", "MP4", "Plays anywhere", Family::Video, true),
    f("webm", "WebM", "Web video", Family::Video, true),
    f("mkv", "MKV", "Matroska", Family::Video, true),
    f("mov", "MOV", "QuickTime", Family::Video, true),
    f("mp3", "MP3", "Plays anywhere", Family::Audio, true),
    f("m4a", "M4A", "AAC audio", Family::Audio, true),
    f("ogg", "OGG", "Vorbis", Family::Audio, true),
    f("opus", "Opus", "Small, voice", Family::Audio, true),
    f("flac", "FLAC", "Lossless", Family::Audio, false),
    f("wav", "WAV", "Uncompressed", Family::Audio, false),
    f("pdf", "PDF", "Document", Family::Pdf, false),
    f("docx", "DOCX", "Word", Family::Text, false),
    f("odt", "ODT", "Writer", Family::Text, false),
    f("rtf", "RTF", "Rich text", Family::Text, false),
    f("txt", "TXT", "Plain text", Family::Text, false),
    f("html", "HTML", "Web page", Family::Text, false),
    f("xlsx", "XLSX", "Excel", Family::Sheet, false),
    f("ods", "ODS", "Calc", Family::Sheet, false),
    f("csv", "CSV", "Plain table", Family::Sheet, false),
    f("pptx", "PPTX", "PowerPoint", Family::Slides, false),
    f("odp", "ODP", "Impress", Family::Slides, false),
];

pub fn format(ext: &str) -> Option<&'static Format> {
    FORMATS.iter().find(|f| f.ext == ext)
}

/// What a content type converts from, if anything.
pub fn family_of(content_type: &str) -> Option<Family> {
    let ct = content_type;
    let office = |kind: &str| ct.starts_with("application/vnd.oasis.opendocument.") && ct.contains(kind);
    Some(match ct {
        "application/pdf" => Family::Pdf,
        "image/gif" => Family::Image,
        _ if ct.starts_with("image/") => Family::Image,
        _ if ct.starts_with("video/") => Family::Video,
        _ if ct.starts_with("audio/") && ct != "audio/x-mpegurl" && ct != "audio/x-scpls" => Family::Audio,
        "application/msword" | "application/rtf" | "text/rtf" => Family::Text,
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => Family::Text,
        _ if office("text") => Family::Text,
        "application/vnd.ms-excel" | "text/csv" => Family::Sheet,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => Family::Sheet,
        _ if office("spreadsheet") => Family::Sheet,
        "application/vnd.ms-powerpoint" => Family::Slides,
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => Family::Slides,
        _ if office("presentation") => Family::Slides,
        _ => return None,
    })
}

/// The tool that turns `from` into `to`, or `None` if it can't be done.
pub fn route(from: Family, to: &Format) -> Option<Tool> {
    use Family::*;
    match (from, to.family) {
        (Image, Image | Pdf) => Some(Tool::Magick),
        (Video, Video | Audio) => Some(Tool::Ffmpeg),
        (Video, Image) if to.ext == "gif" => Some(Tool::Ffmpeg),
        (Audio, Audio) => Some(Tool::Ffmpeg),
        (Pdf, Image) if matches!(to.ext, "png" | "jpg" | "tiff") => Some(Tool::Pdftoppm),
        (Text, Text | Pdf) | (Sheet, Sheet | Pdf) | (Slides, Slides | Pdf) => Some(Tool::Office),
        _ => None,
    }
}

/// Formats every one of `families` can become: the files' own kind first
/// (a video to other videos before a GIF; documents to PDF first), then in
/// `FORMATS` order.
pub fn targets(families: &[Family]) -> Vec<&'static Format> {
    if families.is_empty() {
        return vec![];
    }
    let mut v: Vec<&'static Format> =
        FORMATS.iter().filter(|to| families.iter().all(|&from| route(from, to).is_some())).collect();
    let docs = families.iter().all(|f| matches!(f, Family::Text | Family::Sheet | Family::Slides));
    v.sort_by_key(|to| {
        if families.contains(&to.family) || docs && to.family == Family::Pdf {
            0
        } else if to.family == Family::Image {
            // A picture made from something else: a GIF from a video.
            2
        } else {
            1
        }
    });
    v
}

/// The short list for menus and the wheel: drop the format every file
/// already has (converting a PNG to PNG only makes sense with options).
pub fn quick_targets(families: &[Family], exts: &[String], max: usize) -> Vec<&'static Format> {
    let norm: Vec<String> = exts.iter().map(|e| normalize_ext(e)).collect();
    let same = norm.first().filter(|e| norm.iter().all(|x| x == *e));
    targets(families).into_iter().filter(|t| Some(t.ext) != same.map(String::as_str)).take(max).collect()
}

/// `JPEG` and `jpeg` are `jpg`, `tif` is `tiff`, `htm` is `html`.
pub fn normalize_ext(ext: &str) -> String {
    match ext.to_ascii_lowercase().as_str() {
        "jpeg" | "jpe" => "jpg".into(),
        "tif" => "tiff".into(),
        "htm" => "html".into(),
        e => e.into(),
    }
}

/// How the picture (or video frame) is sized.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Resize {
    #[default]
    Original,
    /// Percent of the original, 1..=400.
    Percent(u32),
    /// Shrink to fit inside the box; 0 means "any" on that side. Never enlarges.
    Fit { w: u32, h: u32 },
    /// Exactly this size, cropped from the middle so nothing is stretched.
    Fill { w: u32, h: u32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub format: &'static Format,
    pub resize: Resize,
    /// 1..=100, for lossy formats.
    pub quality: u32,
    /// Audio bit rate in kbit/s.
    pub audio_kbps: u32,
    /// Aim for a file no bigger than this many bytes.
    pub max_bytes: Option<u64>,
    /// Frames per second for video; `None` keeps the original.
    pub fps: Option<u32>,
    pub drop_audio: bool,
    pub strip_metadata: bool,
    /// Added to the file name before the extension.
    pub suffix: String,
}

impl Options {
    pub fn new(format: &'static Format) -> Self {
        Self {
            format,
            resize: Resize::Original,
            quality: 85,
            audio_kbps: 192,
            max_bytes: None,
            fps: None,
            drop_audio: false,
            strip_metadata: false,
            suffix: String::new(),
        }
    }
}

/// Size the output name, `stem` + suffix + extension.
pub fn output_name(source: &Path, opts: &Options) -> (String, &'static str) {
    let stem = source.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "converted".into());
    (format!("{stem}{}", opts.suffix), opts.format.ext)
}

fn s<T: ToString>(v: T) -> String {
    v.to_string()
}

/// Round down to an even number, at least 2 (video encoders need even sizes).
fn even(v: u32) -> u32 {
    (v / 2 * 2).max(2)
}

/// ImageMagick geometry for `resize`, or `None` to leave the size alone.
fn magick_resize(resize: Resize) -> Vec<String> {
    match resize {
        Resize::Original => vec![],
        Resize::Percent(p) => vec!["-resize".into(), format!("{}%", p.clamp(1, 400))],
        Resize::Fit { w, h } if w == 0 && h == 0 => vec![],
        Resize::Fit { w, h } => {
            let side = |v: u32| if v == 0 { String::new() } else { v.to_string() };
            vec!["-resize".into(), format!("{}x{}>", side(w), side(h))]
        }
        Resize::Fill { w, h } => {
            let (w, h) = (w.max(1), h.max(1));
            vec![
                "-resize".into(),
                format!("{w}x{h}^"),
                "-gravity".into(),
                "center".into(),
                "-extent".into(),
                format!("{w}x{h}"),
            ]
        }
    }
}

/// Formats that hold only one picture: an animated source gives its first frame.
fn single_frame(ext: &str) -> bool {
    !matches!(ext, "gif" | "webp" | "tiff" | "pdf")
}

/// Formats with no transparency: flatten onto white.
fn opaque(ext: &str) -> bool {
    matches!(ext, "jpg" | "bmp")
}

/// `magick` arguments (after the program name) for an image conversion.
/// `quality` overrides `opts.quality` (the file size search tries several);
/// `scale` (percent) shrinks further on top of `opts.resize`.
pub fn magick_args(input: &Path, output: &Path, opts: &Options, quality: u32, scale: Option<u32>) -> Vec<String> {
    let ext = opts.format.ext;
    let mut a = Vec::new();
    let mut src = input.to_string_lossy().into_owned();
    if single_frame(ext) {
        src.push_str("[0]");
    }
    a.push(src);
    a.push("-auto-orient".into());
    a.extend(magick_resize(opts.resize));
    if let Some(p) = scale {
        a.extend(["-resize".into(), format!("{p}%")]);
    }
    if ext == "ico" {
        // Icons hold at most 256×256.
        a.extend(["-resize".into(), "256x256>".into()]);
    }
    if opaque(ext) {
        a.extend(["-background", "white", "-alpha", "remove", "-alpha", "off"].map(s));
    }
    if opts.strip_metadata {
        a.push("-strip".into());
    }
    if opts.format.lossy {
        a.extend(["-quality".into(), quality.clamp(1, 100).to_string()]);
    }
    // An explicit prefix, so the extension can't be read as something else.
    a.push(format!("{}:{}", magick_coder(ext), output.to_string_lossy()));
    a
}

fn magick_coder(ext: &str) -> &'static str {
    match ext {
        "jpg" => "JPEG",
        "png" => "PNG",
        "webp" => "WEBP",
        "avif" => "AVIF",
        "gif" => "GIF",
        "tiff" => "TIFF",
        "bmp" => "BMP",
        "ico" => "ICO",
        "pdf" => "PDF",
        _ => "PNG",
    }
}

/// FFmpeg `scale` filter for `resize`, or `None`.
fn ffmpeg_scale(resize: Resize) -> Option<String> {
    match resize {
        Resize::Original => None,
        Resize::Percent(p) => {
            let p = p.clamp(1, 400);
            Some(format!("scale=trunc(iw*{p}/200)*2:trunc(ih*{p}/200)*2"))
        }
        Resize::Fit { w: 0, h: 0 } => None,
        Resize::Fit { w, h: 0 } => Some(format!("scale='min(iw,{})':-2", even(w))),
        Resize::Fit { w: 0, h } => Some(format!("scale=-2:'min(ih,{})'", even(h))),
        Resize::Fit { w, h } => Some(format!(
            "scale='min(iw,{})':'min(ih,{})':force_original_aspect_ratio=decrease:force_divisible_by=2",
            even(w),
            even(h)
        )),
        Resize::Fill { w, h } => {
            let (w, h) = (even(w), even(h));
            Some(format!("scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h}"))
        }
    }
}

/// x264 / VP9 constant-quality value for a 1..=100 quality.
fn crf(quality: u32, vp9: bool) -> u32 {
    let q = quality.clamp(1, 100);
    if vp9 { 15 + (100 - q) * 35 / 100 } else { 18 + (100 - q) * 33 / 100 }
}

/// Audio bit rate (kbit/s) that keeps a `duration`-second file under `bytes`.
pub fn audio_kbps_for(bytes: u64, duration: f64) -> u32 {
    if duration <= 0.0 {
        return 128;
    }
    // A little headroom for the container.
    let kbps = (bytes as f64 * 8.0 * 0.96 / duration / 1000.0) as u32;
    kbps.clamp(24, 320)
}

/// Video bit rate (kbit/s) for a `duration`-second file under `bytes` with
/// `audio_kbps` of sound, or `None` when even a tiny video would not fit.
pub fn video_kbps_for(bytes: u64, duration: f64, audio_kbps: u32) -> Option<u32> {
    if duration <= 0.0 {
        return None;
    }
    let total = bytes as f64 * 8.0 * 0.94 / duration / 1000.0;
    let video = total - audio_kbps as f64;
    (video >= 50.0).then_some(video as u32)
}

/// What `ffprobe` says about a video or audio file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    /// Seconds; needed to aim for a file size and to show progress.
    pub duration: Option<f64>,
    /// Codec and pixel format of each video stream, cover art left out.
    pub video: Vec<(String, String)>,
    /// Codec of each audio stream.
    pub audio: Vec<String>,
}

/// `ffprobe` arguments whose output `parse_probe` reads.
pub const PROBE_ARGS: [&str; 6] = [
    "-v",
    "error",
    "-show_entries",
    "format=duration:stream=codec_type,codec_name,pix_fmt:stream_disposition=attached_pic",
    "-of",
    "json",
];

pub fn parse_probe(json: &[u8]) -> Source {
    let v: serde_json::Value = serde_json::from_slice(json).unwrap_or_default();
    let mut src = Source {
        duration: v["format"]["duration"].as_str().and_then(|d| d.parse().ok()).filter(|d: &f64| *d > 0.0),
        ..Default::default()
    };
    for st in v["streams"].as_array().into_iter().flatten() {
        let text = |k: &str| st[k].as_str().unwrap_or_default().to_string();
        match st["codec_type"].as_str() {
            Some("video") if st["disposition"]["attached_pic"] != 1 => {
                src.video.push((text("codec_name"), text("pix_fmt")));
            }
            Some("audio") => src.audio.push(text("codec_name")),
            _ => {}
        }
    }
    src
}

/// Which streams can go into the new file as they are. Copying takes a
/// moment and loses nothing; encoding takes minutes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Copy {
    pub video: bool,
    pub audio: bool,
}

/// Streams are copied unless the options ask for something the original
/// isn't: another size, frame rate or file size, or a lower quality than
/// usual. Converting to the same format always encodes, as the point of that
/// is to change the file.
pub fn copyable(input: &Path, src: &Source, opts: &Options) -> Copy {
    let ext = opts.format.ext;
    let same = input.extension().is_some_and(|e| normalize_ext(&e.to_string_lossy()) == ext);
    if same || opts.max_bytes.is_some() {
        return Copy::default();
    }
    let video_fits = |(codec, pix): &(String, String)| match ext {
        // What every player can show: 8-bit H.264.
        "mp4" | "mov" => codec == "h264" && matches!(pix.as_str(), "yuv420p" | "yuvj420p"),
        "webm" => matches!(codec.as_str(), "vp8" | "vp9" | "av1"),
        "mkv" => matches!(codec.as_str(), "h264" | "hevc" | "av1" | "vp8" | "vp9" | "mpeg4" | "mpeg2video"),
        _ => false,
    };
    let audio_fits = |codec: &String| match ext {
        "mp4" | "mov" | "m4a" => codec == "aac",
        "webm" => matches!(codec.as_str(), "opus" | "vorbis"),
        "mkv" => matches!(codec.as_str(), "aac" | "mp3" | "opus" | "vorbis" | "flac" | "ac3" | "eac3" | "dts"),
        "mp3" | "opus" | "flac" => codec == ext,
        "ogg" => codec == "vorbis",
        _ => false,
    };
    let usual = Options::new(opts.format);
    Copy {
        video: opts.resize == Resize::Original
            && opts.fps.is_none()
            && opts.quality >= usual.quality
            && !src.video.is_empty()
            && src.video.iter().all(video_fits),
        // A song is converted to change its bit rate as often as its format;
        // only the sound of a video is taken as it is.
        audio: opts.audio_kbps >= usual.audio_kbps
            && !src.video.is_empty()
            && !src.audio.is_empty()
            && src.audio.iter().all(audio_fits),
    }
}

/// `ffmpeg` arguments for a video or audio conversion. `duration` (seconds)
/// is needed only to aim for a file size.
pub fn ffmpeg_args(input: &Path, output: &Path, opts: &Options, duration: Option<f64>, copy: Copy) -> Vec<String> {
    let ext = opts.format.ext;
    let mut a: Vec<String> =
        ["-hide_banner", "-nostdin", "-loglevel", "error", "-nostats", "-stats_period", "0.1", "-progress", "pipe:1"]
            .map(s)
            .into();
    a.extend(["-y", "-i"].map(s));
    a.push(input.to_string_lossy().into_owned());
    a.push("-sn".into());
    if opts.strip_metadata {
        a.extend(["-map_metadata", "-1"].map(s));
    }

    let audio_only = opts.format.family == Family::Audio;
    // Aim for a size: work out the bit rates.
    let mut audio_kbps = opts.audio_kbps;
    let mut video_kbps = None;
    if let (Some(bytes), Some(d)) = (opts.max_bytes, duration) {
        if audio_only {
            audio_kbps = audio_kbps_for(bytes, d);
        } else if ext != "gif" {
            let a_kbps = if opts.drop_audio { 0 } else { audio_kbps.min(128) };
            audio_kbps = a_kbps.max(32);
            video_kbps = video_kbps_for(bytes, d, a_kbps);
        }
    }

    if audio_only {
        a.push("-vn".into());
        if copy.audio {
            a.extend(["-c:a", "copy"].map(s));
            a.push(output.to_string_lossy().into_owned());
            return a;
        }
        let codec: &[&str] = match ext {
            "mp3" => &["-c:a", "libmp3lame"],
            "m4a" => &["-c:a", "aac"],
            "ogg" => &["-c:a", "libvorbis"],
            "opus" => &["-c:a", "libopus"],
            "flac" => &["-c:a", "flac"],
            _ => &["-c:a", "pcm_s16le"],
        };
        a.extend(codec.iter().map(|v| v.to_string()));
        if ext == "mp3" {
            // LAME rounds to its own rates, sometimes up: pick one at or below.
            const RATES: [u32; 14] = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
            audio_kbps = RATES.into_iter().rev().find(|r| *r <= audio_kbps).unwrap_or(32);
        }
        if opts.format.lossy {
            a.extend(["-b:a".into(), format!("{audio_kbps}k")]);
        }
        a.push(output.to_string_lossy().into_owned());
        return a;
    }

    if ext == "gif" {
        // A palette made from the clip itself; plain GIF encoding is blotchy.
        let fps = opts.fps.unwrap_or(12).min(30);
        let scale = ffmpeg_scale(match opts.resize {
            Resize::Original => Resize::Fit { w: 480, h: 0 },
            r => r,
        })
        .map(|s| format!("{s}:flags=lanczos,"))
        .unwrap_or_default();
        a.extend([
            "-an".into(),
            "-filter_complex".into(),
            format!("fps={fps},{scale}split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer"),
        ]);
        a.push(output.to_string_lossy().into_owned());
        return a;
    }

    let vp9 = ext == "webm";
    if copy.video {
        a.extend(["-c:v", "copy"].map(s));
    } else {
        encode_video(&mut a, opts, vp9, video_kbps);
    }
    if opts.drop_audio {
        a.push("-an".into());
    } else if copy.audio {
        a.extend(["-c:a", "copy"].map(s));
    } else {
        a.extend(["-c:a".into(), if vp9 { "libopus" } else { "aac" }.into()]);
        a.extend(["-b:a".into(), format!("{audio_kbps}k")]);
    }
    if matches!(ext, "mp4" | "mov") {
        a.extend(["-movflags", "+faststart"].map(s));
    }
    a.push(output.to_string_lossy().into_owned());
    a
}

/// Size, frame rate, codec and rate control for a video that is encoded.
fn encode_video(a: &mut Vec<String>, opts: &Options, vp9: bool, kbps: Option<u32>) {
    let mut filters = Vec::new();
    if let Some(sc) = ffmpeg_scale(opts.resize) {
        filters.push(sc);
    }
    if let Some(fps) = opts.fps {
        filters.push(format!("fps={fps}"));
    }
    if !filters.is_empty() {
        a.extend(["-vf".into(), filters.join(",")]);
    }
    // Measured on 1080p: these take a half (H.264) and a sixth (VP9) of the
    // time of the slower presets, for the same quality at about the same size.
    if vp9 {
        a.extend(["-c:v", "libvpx-vp9", "-row-mt", "1", "-tile-columns", "3"].map(s));
        a.extend(["-deadline", "realtime", "-cpu-used", "8"].map(s));
    } else {
        a.extend(["-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p"].map(s));
    }
    match kbps {
        Some(k) => a.extend([
            "-b:v".into(),
            format!("{k}k"),
            "-maxrate".into(),
            format!("{}k", k * 3 / 2),
            "-bufsize".into(),
            format!("{}k", k * 2),
        ]),
        None => {
            a.extend(["-crf".into(), crf(opts.quality, vp9).to_string()]);
            if vp9 {
                a.extend(["-b:v", "0"].map(s));
            }
        }
    }
}

/// "12 s left", "3 min left", from how long `fraction` of the work took.
/// `None` while it is too early to tell.
pub fn time_left(elapsed: f64, fraction: f64) -> Option<String> {
    if elapsed < 2.0 || !(0.02..1.0).contains(&fraction) {
        return None;
    }
    let left = elapsed * (1.0 - fraction) / fraction;
    Some(match left.ceil() as u64 {
        // In steps, so the number doesn't flicker.
        n @ 0..=10 => format!("{} s left", n.max(1)),
        n @ 11..=55 => format!("{} s left", n.div_ceil(5) * 5),
        n @ 56..=3569 => format!("{} min left", (n + 30) / 60),
        n => format!("{} h {} min left", n / 3600, n % 3600 / 60),
    })
}

/// `pdftoppm` arguments: every page as `<prefix>-N.<ext>`.
pub fn pdftoppm_args(input: &Path, prefix: &Path, opts: &Options) -> Vec<String> {
    let mut a = match opts.format.ext {
        "jpg" => vec!["-jpeg".into(), "-jpegopt".into(), format!("quality={}", opts.quality.clamp(1, 100))],
        "tiff" => vec!["-tiff".into()],
        _ => vec!["-png".into()],
    };
    match opts.resize {
        Resize::Percent(p) => a.extend(["-r".into(), (150 * p.clamp(1, 400) / 100).max(10).to_string()]),
        Resize::Fit { w, h } | Resize::Fill { w, h } if w > 0 || h > 0 => {
            let side = |v: u32| if v == 0 { "-1".to_string() } else { v.to_string() };
            a.extend(["-scale-to-x".into(), side(w), "-scale-to-y".into(), side(h)]);
        }
        _ => a.extend(["-r", "150"].map(s)),
    }
    a.push(input.to_string_lossy().into_owned());
    a.push(prefix.to_string_lossy().into_owned());
    a
}

/// The `--convert-to` value LibreOffice needs for `ext`.
pub fn office_filter(ext: &str) -> String {
    match ext {
        // Plain UTF-8 text, not the platform's default encoding.
        "txt" => "txt:Text (encoded):UTF8".into(),
        "csv" => "csv:Text - txt - csv (StarCalc):44,34,76".into(),
        "html" => "html:XHTML Writer File:UTF8".into(),
        e => e.into(),
    }
}

/// `progress` line from FFmpeg's `-progress` output: seconds done.
pub fn ffmpeg_progress(line: &str) -> Option<f64> {
    let v = line.strip_prefix("out_time_us=").or_else(|| line.strip_prefix("out_time_ms="))?;
    v.trim().parse::<i64>().ok().filter(|v| *v >= 0).map(|us| us as f64 / 1_000_000.0)
}

/// Which options matter for a conversion into `to` from `from`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Knobs {
    pub resize: bool,
    pub quality: bool,
    pub audio_rate: bool,
    pub max_size: bool,
    pub video: bool,
    pub metadata: bool,
}

pub fn knobs(from: &[Family], to: &Format) -> Knobs {
    let any = |fam: Family| from.contains(&fam);
    let media = matches!(to.family, Family::Image | Family::Video | Family::Audio) || any(Family::Image);
    let visual = matches!(to.family, Family::Image | Family::Video) || (to.family == Family::Pdf && any(Family::Image));
    Knobs {
        resize: visual || (any(Family::Pdf) && to.family == Family::Image),
        quality: to.lossy && to.family != Family::Audio,
        audio_rate: to.family == Family::Audio && to.lossy || to.family == Family::Video,
        max_size: media && (to.lossy || to.family == Family::Image) && !any(Family::Pdf),
        video: to.family == Family::Video,
        metadata: media && !any(Family::Pdf),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn exts(v: &[&Format]) -> Vec<&'static str> {
        v.iter().map(|f| f.ext).collect()
    }

    #[test]
    fn families_from_content_types() {
        assert_eq!(family_of("image/jpeg"), Some(Family::Image));
        assert_eq!(family_of("video/x-matroska"), Some(Family::Video));
        assert_eq!(family_of("audio/flac"), Some(Family::Audio));
        assert_eq!(family_of("application/pdf"), Some(Family::Pdf));
        assert_eq!(family_of("application/vnd.oasis.opendocument.spreadsheet"), Some(Family::Sheet));
        assert_eq!(
            family_of("application/vnd.openxmlformats-officedocument.presentationml.presentation"),
            Some(Family::Slides)
        );
        assert_eq!(family_of("text/plain"), None);
        assert_eq!(family_of("inode/directory"), None);
    }

    #[test]
    fn targets_are_shared_by_every_file() {
        assert!(exts(&targets(&[Family::Image])).starts_with(&["png", "jpg", "webp"]));
        assert!(targets(&[Family::Image]).iter().any(|f| f.ext == "pdf"));
        // Video and audio share the audio formats.
        assert_eq!(exts(&targets(&[Family::Video, Family::Audio])), ["mp3", "m4a", "ogg", "opus", "flac", "wav"]);
        // Images and videos can both become GIFs.
        assert_eq!(exts(&targets(&[Family::Image, Family::Video])), ["gif"]);
        assert_eq!(exts(&targets(&[Family::Sheet])), ["pdf", "xlsx", "ods", "csv"]);
        assert_eq!(exts(&targets(&[Family::Pdf])), ["png", "jpg", "tiff"]);
        assert!(targets(&[Family::Text, Family::Audio]).is_empty());
        // A video's own kind comes first.
        assert_eq!(exts(&targets(&[Family::Video]))[..5], ["mp4", "webm", "mkv", "mov", "mp3"]);
        assert_eq!(targets(&[Family::Video]).last().unwrap().ext, "gif");
        assert_eq!(exts(&targets(&[Family::Text]))[..2], ["pdf", "docx"]);
        assert!(targets(&[]).is_empty());
    }

    #[test]
    fn quick_targets_skip_the_current_format() {
        let q = quick_targets(&[Family::Image], &["JPEG".into(), "jpg".into()], 4);
        assert_eq!(exts(&q), ["png", "webp", "avif", "gif"]);
        let mixed = quick_targets(&[Family::Image], &["png".into(), "jpg".into()], 2);
        assert_eq!(exts(&mixed), ["png", "jpg"]);
    }

    #[test]
    fn magick_flattens_resizes_and_names_the_coder() {
        let mut o = Options::new(format("jpg").unwrap());
        o.resize = Resize::Fit { w: 1920, h: 0 };
        o.strip_metadata = true;
        let a = magick_args(Path::new("/p/a b.png"), Path::new("/t/out.jpg"), &o, 70, None);
        assert_eq!(
            a,
            [
                "/p/a b.png[0]",
                "-auto-orient",
                "-resize",
                "1920x>",
                "-background",
                "white",
                "-alpha",
                "remove",
                "-alpha",
                "off",
                "-strip",
                "-quality",
                "70",
                "JPEG:/t/out.jpg"
            ]
        );
        let mut o = Options::new(format("webp").unwrap());
        o.resize = Resize::Fill { w: 100, h: 50 };
        let a = magick_args(Path::new("/a.gif"), Path::new("/o.webp"), &o, 85, Some(50));
        assert_eq!(a[0], "/a.gif", "animations stay animated");
        assert!(a.windows(6).any(|w| w == ["-resize", "100x50^", "-gravity", "center", "-extent", "100x50"]));
        assert!(a.windows(2).any(|w| w == ["-resize", "50%"]));
        // Lossless formats take no quality.
        let o = Options::new(format("png").unwrap());
        assert!(!magick_args(Path::new("/a"), Path::new("/b"), &o, 85, None).contains(&"-quality".to_string()));
    }

    #[test]
    fn ffmpeg_video_quality_or_bitrate() {
        let mut o = Options::new(format("mp4").unwrap());
        o.resize = Resize::Fit { w: 1281, h: 0 };
        o.fps = Some(30);
        let a = ffmpeg_args(Path::new("/in.mkv"), Path::new("/out.mp4"), &o, None, Copy::default());
        let joined = a.join(" ");
        assert!(joined.contains("-vf scale='min(iw,1280)':-2,fps=30"), "{joined}");
        assert!(joined.contains("-c:v libx264") && joined.contains("-crf 22"), "{joined}");
        assert!(joined.contains("-c:a aac -b:a 192k") && joined.ends_with("-movflags +faststart /out.mp4"));
        assert!(joined.contains("-sn"));

        // 10 MB for 100 s, no sound: about 752 kbit/s of video.
        o.max_bytes = Some(10_000_000);
        o.drop_audio = true;
        let a = ffmpeg_args(Path::new("/in.mkv"), Path::new("/out.mp4"), &o, Some(100.0), Copy::default()).join(" ");
        assert!(a.contains("-b:v 752k -maxrate 1128k -bufsize 1504k") && a.contains(" -an "), "{a}");
        assert!(!a.contains("-crf"));

        let o = Options::new(format("webm").unwrap());
        let a = ffmpeg_args(Path::new("/i"), Path::new("/o.webm"), &o, None, Copy::default()).join(" ");
        assert!(a.contains("libvpx-vp9") && a.contains("-crf 20 -b:v 0") && a.contains("-c:a libopus"), "{a}");
    }

    #[test]
    fn ffmpeg_audio_and_gif() {
        let mut o = Options::new(format("mp3").unwrap());
        o.max_bytes = Some(1_000_000);
        let a = ffmpeg_args(Path::new("/s.flac"), Path::new("/o.mp3"), &o, Some(60.0), Copy::default()).join(" ");
        assert!(a.contains("-vn -c:a libmp3lame -b:a 128k"), "{a}");
        let o = Options::new(format("flac").unwrap());
        let a = ffmpeg_args(Path::new("/s.wav"), Path::new("/o.flac"), &o, None, Copy::default()).join(" ");
        assert!(a.ends_with("-c:a flac /o.flac"), "{a}");
        let o = Options::new(format("gif").unwrap());
        let a = ffmpeg_args(Path::new("/v.mp4"), Path::new("/o.gif"), &o, None, Copy::default()).join(" ");
        assert!(a.contains("fps=12,scale='min(iw,480)':-2:flags=lanczos,split"), "{a}");
    }

    fn source(video: &[(&str, &str)], audio: &[&str]) -> Source {
        Source {
            duration: Some(10.0),
            video: video.iter().map(|(c, p)| (c.to_string(), p.to_string())).collect(),
            audio: audio.iter().map(|c| c.to_string()).collect(),
        }
    }

    #[test]
    fn streams_that_fit_are_copied() {
        let both = Copy { video: true, audio: true };
        let mkv = Path::new("/in.mkv");
        let h264 = source(&[("h264", "yuv420p")], &["aac"]);
        let mp4 = Options::new(format("mp4").unwrap());
        assert_eq!(copyable(mkv, &h264, &mp4), both);
        let a = ffmpeg_args(mkv, Path::new("/o.mp4"), &mp4, None, both).join(" ");
        assert!(a.contains("-c:v copy -c:a copy -movflags +faststart") && !a.contains("libx264"), "{a}");

        // Only the stream that doesn't fit is encoded.
        let dts = source(&[("h264", "yuv420p")], &["dts"]);
        assert_eq!(copyable(mkv, &dts, &mp4), Copy { video: true, audio: false });
        // HEVC and 10-bit H.264 don't play everywhere, which is what MP4 is for.
        assert!(!copyable(mkv, &source(&[("hevc", "yuv420p")], &[]), &mp4).video);
        assert!(!copyable(mkv, &source(&[("h264", "yuv420p10le")], &[]), &mp4).video);
        assert_eq!(copyable(mkv, &h264, &Options::new(format("webm").unwrap())), Copy::default());
        // The sound of a video, but not a song.
        let m4a = Options::new(format("m4a").unwrap());
        assert!(copyable(mkv, &h264, &m4a).audio);
        assert!(!copyable(Path::new("/s.mka"), &source(&[], &["aac"]), &m4a).audio);
        // An unreadable file is encoded, so FFmpeg gets to say what is wrong.
        assert_eq!(copyable(mkv, &Source::default(), &mp4), Copy::default());
    }

    #[test]
    fn asking_for_a_change_encodes() {
        let src = source(&[("h264", "yuv420p")], &["aac"]);
        let usual = Options::new(format("mp4").unwrap());
        let video = |o: Options| copyable(Path::new("/in.mkv"), &src, &o).video;
        assert!(video(Options { quality: 100, drop_audio: true, ..usual.clone() }));
        assert!(!video(Options { quality: 60, ..usual.clone() }));
        assert!(!video(Options { fps: Some(30), ..usual.clone() }));
        assert!(!video(Options { resize: Resize::Percent(50), ..usual.clone() }));
        assert!(!video(Options { max_bytes: Some(1), ..usual.clone() }));
        assert!(!copyable(Path::new("/in.MP4"), &src, &usual).video, "same format");
        assert!(!copyable(Path::new("/in.mkv"), &src, &Options { audio_kbps: 96, ..usual }).audio);
    }

    #[test]
    fn probe_output() {
        let json = br#"{"streams":[
            {"codec_name":"h264","codec_type":"video","pix_fmt":"yuv420p","disposition":{"attached_pic":0}},
            {"codec_name":"aac","codec_type":"audio","disposition":{"attached_pic":0}},
            {"codec_name":"mjpeg","codec_type":"video","pix_fmt":"yuvj444p","disposition":{"attached_pic":1}}],
            "format":{"duration":"10.000000"}}"#;
        assert_eq!(parse_probe(json), source(&[("h264", "yuv420p")], &["aac"]));
        assert_eq!(parse_probe(b""), Source::default());
    }

    #[test]
    fn time_left_is_steady() {
        assert_eq!(time_left(1.0, 0.5), None);
        assert_eq!(time_left(10.0, 0.0), None);
        assert_eq!(time_left(10.0, 0.5).as_deref(), Some("10 s left"));
        assert_eq!(time_left(10.0, 0.2).as_deref(), Some("40 s left"));
        assert_eq!(time_left(60.0, 0.25).as_deref(), Some("3 min left"));
        assert_eq!(time_left(3600.0, 0.4).as_deref(), Some("1 h 30 min left"));
    }

    #[test]
    fn size_budget_math() {
        assert_eq!(audio_kbps_for(1_000_000, 60.0), 128);
        assert_eq!(audio_kbps_for(100_000_000, 10.0), 320);
        assert_eq!(video_kbps_for(1_000_000, 600.0, 128), None);
        assert_eq!(crf(100, false), 18);
        assert_eq!(crf(1, false), 50);
    }

    #[test]
    fn pdf_pages_and_progress_lines() {
        let mut o = Options::new(format("jpg").unwrap());
        o.resize = Resize::Percent(200);
        let a = pdftoppm_args(Path::new("/d.pdf"), &PathBuf::from("/t/d"), &o);
        assert_eq!(a, ["-jpeg", "-jpegopt", "quality=85", "-r", "300", "/d.pdf", "/t/d"]);
        assert_eq!(ffmpeg_progress("out_time_us=1500000"), Some(1.5));
        assert_eq!(ffmpeg_progress("out_time_us=N/A"), None);
        assert_eq!(ffmpeg_progress("frame=1"), None);
    }

    #[test]
    fn options_shown_for_each_kind() {
        let k = knobs(&[Family::Image], format("webp").unwrap());
        assert!(k.resize && k.quality && k.max_size && !k.video && !k.audio_rate);
        let k = knobs(&[Family::Image], format("png").unwrap());
        assert!(k.resize && !k.quality && k.max_size);
        let k = knobs(&[Family::Video], format("mp4").unwrap());
        assert!(k.resize && k.quality && k.video && k.audio_rate && k.max_size);
        let k = knobs(&[Family::Audio], format("flac").unwrap());
        assert!(!k.resize && !k.quality && !k.audio_rate && !k.max_size);
        let k = knobs(&[Family::Text], format("pdf").unwrap());
        assert_eq!(k, Knobs::default());
        let k = knobs(&[Family::Pdf], format("png").unwrap());
        assert!(k.resize && !k.max_size);
    }

    #[test]
    fn output_names_keep_the_stem() {
        let mut o = Options::new(format("webp").unwrap());
        o.suffix = "-small".into();
        assert_eq!(output_name(Path::new("/x/photo.final.JPG"), &o), ("photo.final-small".into(), "webp"));
    }
}
