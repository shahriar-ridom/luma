//! Convert dialog: every format the selection can become, with size,
//! quality, file size limit and where the results go.

use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};

use crate::core::convert::{self, Family, Format, Options, Resize};

thread_local! {
    /// The last settings used, offered again next time.
    static LAST: RefCell<Option<Options>> = const { RefCell::new(None) };
}

const DIMENSIONS: [&str; 4] = ["Original size", "Scale", "Fit within", "Crop to fill"];
const AUDIO_KBPS: [u32; 7] = [64, 96, 128, 160, 192, 256, 320];
const FPS: [Option<u32>; 5] = [None, Some(60), Some(30), Some(24), Some(15)];

pub struct Setup {
    pub families: Vec<Family>,
    /// Extensions of the selected files (the format they already have is marked).
    pub exts: Vec<String>,
    /// "3 images · 12.4 MB"
    pub summary: String,
    pub initial: Option<&'static Format>,
    /// Where results go unless another folder is chosen.
    pub here: PathBuf,
}

/// `on_go(options, folder)`; `folder` is `None` for next to each original.
pub fn show(parent: &gtk::Window, setup: Setup, on_go: Rc<dyn Fn(Options, Option<PathBuf>)>) {
    let formats = convert::targets(&setup.families);
    if formats.is_empty() {
        return;
    }
    let last = LAST.with(|l| l.borrow().clone());
    let same: Vec<String> = setup.exts.iter().map(|e| convert::normalize_ext(e)).collect();
    let start = setup
        .initial
        .or_else(|| last.as_ref().map(|o| o.format).filter(|f| formats.contains(f)))
        .or_else(|| formats.iter().copied().find(|f| !same.iter().any(|e| e == f.ext)))
        .unwrap_or(formats[0]);
    let chosen: Rc<Cell<&'static Format>> = Rc::new(Cell::new(start));
    let base = last.unwrap_or_else(|| Options::new(start));

    // ---- format tiles --------------------------------------------------------
    let tiles = gtk::FlowBox::new();
    tiles.set_selection_mode(gtk::SelectionMode::None);
    tiles.set_homogeneous(true);
    tiles.set_min_children_per_line(3);
    tiles.set_max_children_per_line(5);
    tiles.set_row_spacing(8);
    tiles.set_column_spacing(8);
    tiles.add_css_class("fm-convert-tiles");
    let mut group: Option<gtk::ToggleButton> = None;
    let mut tile_of = Vec::new();
    for &f in &formats {
        let name = gtk::Label::new(Some(f.label));
        name.add_css_class("fm-convert-name");
        let note_text = if same.iter().any(|e| e == f.ext) { "Same format" } else { f.note };
        let note = gtk::Label::new(Some(note_text));
        note.add_css_class("fm-convert-note");
        note.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
        col.append(&name);
        col.append(&note);
        let t = gtk::ToggleButton::new();
        t.set_child(Some(&col));
        t.add_css_class("flat");
        t.add_css_class("fm-convert-tile");
        t.set_tooltip_text(Some(&format!("{} · .{}", f.note, f.ext)));
        if let Some(g) = &group {
            t.set_group(Some(g));
        } else {
            group = Some(t.clone());
        }
        t.set_active(f == start);
        tiles.append(&t);
        tile_of.push((t, f));
    }
    let format_group = adw::PreferencesGroup::new();
    format_group.set_title("Format");
    format_group.add(&tiles);

    // ---- size ------------------------------------------------------------------
    let dims = adw::ComboRow::new();
    dims.set_title("Dimensions");
    dims.set_model(Some(&gtk::StringList::new(&DIMENSIONS)));
    let scale = adw::SpinRow::with_range(1.0, 400.0, 5.0);
    scale.set_title("Scale");
    scale.set_subtitle("Percent of the original");
    scale.set_value(50.0);
    let width = adw::SpinRow::with_range(0.0, 16384.0, 10.0);
    width.set_title("Width");
    let height = adw::SpinRow::with_range(0.0, 16384.0, 10.0);
    height.set_title("Height");
    match base.resize {
        Resize::Original => dims.set_selected(0),
        Resize::Percent(p) => {
            dims.set_selected(1);
            scale.set_value(f64::from(p));
        }
        Resize::Fit { w, h } | Resize::Fill { w, h } => {
            dims.set_selected(if matches!(base.resize, Resize::Fit { .. }) { 2 } else { 3 });
            width.set_value(f64::from(w));
            height.set_value(f64::from(h));
        }
    }
    if width.value() == 0.0 && height.value() == 0.0 {
        width.set_value(1920.0);
        height.set_value(1080.0);
    }
    let size_group = adw::PreferencesGroup::new();
    size_group.set_title("Size");
    for r in [dims.upcast_ref::<gtk::Widget>(), scale.upcast_ref(), width.upcast_ref(), height.upcast_ref()] {
        size_group.add(r);
    }

    // ---- quality and file size -------------------------------------------------
    let quality = gtk::Scale::with_range(gtk::Orientation::Horizontal, 1.0, 100.0, 1.0);
    quality.set_value(f64::from(base.quality));
    quality.set_hexpand(true);
    quality.set_width_request(180);
    quality.set_valign(gtk::Align::Center);
    quality.set_draw_value(false);
    quality.add_css_class("fm-convert-quality");
    let qval = gtk::Label::new(None);
    qval.add_css_class("fm-convert-value");
    qval.set_width_chars(4);
    qval.set_xalign(1.0);
    let set_q = {
        let qval = qval.clone();
        move |v: f64| qval.set_text(&format!("{}%", v.round() as u32))
    };
    set_q(quality.value());
    quality.connect_value_changed(move |s| set_q(s.value()));
    let quality_row = adw::ActionRow::new();
    quality_row.set_title("Quality");
    quality_row.add_suffix(&quality);
    quality_row.add_suffix(&qval);

    let audio = adw::ComboRow::new();
    audio.set_title("Audio quality");
    let labels: Vec<String> = AUDIO_KBPS.iter().map(|k| format!("{k} kbit/s")).collect();
    audio.set_model(Some(&gtk::StringList::new(&labels.iter().map(String::as_str).collect::<Vec<_>>())));
    audio.set_selected(AUDIO_KBPS.iter().position(|k| *k == base.audio_kbps).unwrap_or(4) as u32);

    let limit = adw::ExpanderRow::new();
    limit.set_title("Limit file size");
    limit.set_subtitle("Aim for files no bigger than this");
    limit.set_show_enable_switch(true);
    let amount = adw::SpinRow::with_range(1.0, 100_000.0, 1.0);
    amount.set_title("Largest size");
    amount.set_digits(1);
    let unit = gtk::DropDown::from_strings(&["KB", "MB"]);
    unit.set_valign(gtk::Align::Center);
    amount.add_suffix(&unit);
    match base.max_bytes {
        Some(b) if b >= 1_000_000 => {
            amount.set_value(b as f64 / 1e6);
            unit.set_selected(1);
        }
        Some(b) => amount.set_value((b as f64 / 1e3).max(1.0)),
        None => {
            amount.set_value(500.0);
            unit.set_selected(0);
        }
    }
    limit.set_enable_expansion(base.max_bytes.is_some());
    limit.set_expanded(base.max_bytes.is_some());
    limit.add_row(&amount);

    let quality_group = adw::PreferencesGroup::new();
    quality_group.set_title("Quality");
    quality_group.add(&quality_row);
    quality_group.add(&audio);
    quality_group.add(&limit);

    // ---- video -------------------------------------------------------------------
    let fps = adw::ComboRow::new();
    fps.set_title("Frame rate");
    fps.set_model(Some(&gtk::StringList::new(&["Original", "60 fps", "30 fps", "24 fps", "15 fps"])));
    fps.set_selected(FPS.iter().position(|f| *f == base.fps).unwrap_or(0) as u32);
    let mute = adw::SwitchRow::new();
    mute.set_title("Remove sound");
    mute.set_active(base.drop_audio);
    let video_group = adw::PreferencesGroup::new();
    video_group.set_title("Video");
    video_group.add(&fps);
    video_group.add(&mute);

    // ---- output ------------------------------------------------------------------
    let strip = adw::SwitchRow::new();
    strip.set_title("Remove metadata");
    strip.set_subtitle("Camera, location and editing details");
    strip.set_active(base.strip_metadata);
    let suffix = adw::EntryRow::new();
    suffix.set_title("Add to name");
    suffix.set_text(&base.suffix);
    let folder: Rc<RefCell<Option<PathBuf>>> = Rc::default();
    let save_to = adw::ActionRow::new();
    save_to.set_title("Save to");
    save_to.set_subtitle("Next to the originals");
    let pick = gtk::Button::with_label("Choose…");
    pick.set_valign(gtk::Align::Center);
    let reset = gtk::Button::from_icon_name(crate::application::icons::themed("luma-undo-symbolic"));
    reset.add_css_class("flat");
    reset.set_valign(gtk::Align::Center);
    reset.set_tooltip_text(Some("Next to the originals"));
    reset.set_visible(false);
    save_to.add_suffix(&reset);
    save_to.add_suffix(&pick);
    let output_group = adw::PreferencesGroup::new();
    output_group.set_title("Output");
    output_group.add(&save_to);
    output_group.add(&suffix);
    output_group.add(&strip);

    // ---- layout ------------------------------------------------------------------
    let banner = adw::Banner::new("");
    let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
    body.set_margin_top(12);
    body.set_margin_bottom(18);
    body.set_margin_start(18);
    body.set_margin_end(18);
    for g in [&format_group, &size_group, &quality_group, &video_group, &output_group] {
        body.append(g);
    }
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(560);
    clamp.set_child(Some(&body));
    let sw = gtk::ScrolledWindow::new();
    sw.set_hscrollbar_policy(gtk::PolicyType::Never);
    sw.set_propagate_natural_height(true);
    sw.set_child(Some(&clamp));
    sw.set_vexpand(true);

    let status = gtk::Label::new(None);
    status.add_css_class("dim-label");
    status.set_xalign(0.0);
    status.set_hexpand(true);
    status.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let cancel = gtk::Button::with_label("Cancel");
    let go = gtk::Button::with_label("Convert");
    go.add_css_class("suggested-action");
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bar.add_css_class("fm-convert-bar");
    bar.append(&status);
    bar.append(&cancel);
    bar.append(&go);

    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new("Convert", &setup.summary)));
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.add_top_bar(&banner);
    tv.set_content(Some(&sw));
    tv.add_bottom_bar(&bar);
    let dialog = adw::Dialog::builder().title("Convert").content_width(540).content_height(680).child(&tv).build();
    dialog.add_css_class("fm-convert");

    // ---- behaviour -----------------------------------------------------------------
    let families = setup.families.clone();
    let count = setup.exts.len();
    let refresh: Rc<dyn Fn()> = {
        let (dims, scale, width, height) = (dims.clone(), scale.clone(), width.clone(), height.clone());
        let (size_group, quality_group, video_group) = (size_group.clone(), quality_group.clone(), video_group.clone());
        let (quality_row, audio, limit, strip, mute) =
            (quality_row.clone(), audio.clone(), limit.clone(), strip.clone(), mute.clone());
        let (banner, go, status, chosen, folder) =
            (banner.clone(), go.clone(), status.clone(), chosen.clone(), folder.clone());
        Rc::new(move || {
            let f = chosen.get();
            let k = convert::knobs(&families, f);
            size_group.set_visible(k.resize);
            let mode = dims.selected();
            scale.set_visible(mode == 1);
            width.set_visible(mode >= 2);
            height.set_visible(mode >= 2);
            let fit = mode == 2;
            width.set_subtitle(if fit { "Pixels, 0 for any" } else { "Pixels" });
            height.set_subtitle(if fit { "Pixels, 0 for any" } else { "Pixels" });
            quality_row.set_visible(k.quality);
            quality_row.set_subtitle(if k.video {
                "85% or more keeps the original picture when the format can hold it, which is also the fastest"
            } else {
                "Lower makes smaller files"
            });
            audio.set_visible(k.audio_rate);
            limit.set_visible(k.max_size);
            audio.set_sensitive(!(k.video && mute.is_active()));
            quality_group.set_visible(k.quality || k.audio_rate || k.max_size);
            video_group.set_visible(k.video);
            strip.set_visible(k.metadata);
            match crate::services::convert::missing_tool(&families, f) {
                Some(pkg) => {
                    banner.set_title(&format!("Install {pkg} to convert to {}", f.label));
                    banner.set_revealed(true);
                    go.set_sensitive(false);
                }
                None => {
                    banner.set_revealed(false);
                    go.set_sensitive(true);
                }
            }
            let files = if count == 1 { "1 file".to_string() } else { format!("{count} files") };
            let place = match folder.borrow().as_ref().and_then(|p| p.file_name()) {
                Some(n) => format!("in {}", n.to_string_lossy()),
                None => "next to the originals".into(),
            };
            status.set_text(&format!("{files} to {} · {place}", f.label));
        })
    };
    for (t, f) in &tile_of {
        let (c, r, f) = (chosen.clone(), refresh.clone(), *f);
        t.connect_toggled(move |t| {
            if t.is_active() {
                c.set(f);
                r();
            }
        });
    }
    let r = refresh.clone();
    dims.connect_selected_notify(move |_| r());
    let r = refresh.clone();
    mute.connect_active_notify(move |_| r());

    let (f, r, row, rs) = (folder.clone(), refresh.clone(), save_to.clone(), reset.clone());
    let start_dir = setup.here.clone();
    let d = dialog.clone();
    pick.connect_clicked(move |_| {
        let fd = gtk::FileDialog::new();
        fd.set_title("Save converted files to");
        fd.set_initial_folder(Some(&gio::File::for_path(f.borrow().as_ref().unwrap_or(&start_dir))));
        let (f, r, row, rs) = (f.clone(), r.clone(), row.clone(), rs.clone());
        let win = d.root().and_downcast::<gtk::Window>();
        glib::spawn_future_local(async move {
            if let Some(p) = fd.select_folder_future(win.as_ref()).await.ok().and_then(|f| f.path()) {
                row.set_subtitle(&p.to_string_lossy());
                *f.borrow_mut() = Some(p);
                rs.set_visible(true);
                r();
            }
        });
    });
    let (f, r, row) = (folder.clone(), refresh.clone(), save_to.clone());
    reset.connect_clicked(move |b| {
        *f.borrow_mut() = None;
        row.set_subtitle("Next to the originals");
        b.set_visible(false);
        r();
    });

    let d = dialog.clone();
    cancel.connect_clicked(move |_| {
        d.close();
    });
    let d = dialog.clone();
    go.connect_clicked(move |_| {
        let resize = match dims.selected() {
            1 => Resize::Percent(scale.value() as u32),
            2 => Resize::Fit { w: width.value() as u32, h: height.value() as u32 },
            3 => Resize::Fill { w: (width.value() as u32).max(1), h: (height.value() as u32).max(1) },
            _ => Resize::Original,
        };
        let mult = if unit.selected() == 1 { 1e6 } else { 1e3 };
        let opts = Options {
            format: chosen.get(),
            resize,
            quality: quality.value().round() as u32,
            audio_kbps: AUDIO_KBPS.get(audio.selected() as usize).copied().unwrap_or(192),
            max_bytes: (limit.enables_expansion()).then(|| (amount.value() * mult) as u64),
            fps: FPS.get(fps.selected() as usize).copied().flatten(),
            drop_audio: mute.is_active(),
            strip_metadata: strip.is_active(),
            suffix: suffix.text().trim().replace('/', "-"),
        };
        LAST.with(|l| *l.borrow_mut() = Some(opts.clone()));
        d.close();
        on_go(opts, folder.borrow().clone());
    });

    refresh();
    dialog.present(Some(parent));
}
