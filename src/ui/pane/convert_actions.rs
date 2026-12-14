//! Converting the selection: the Convert submenu, the convert wheel
//! (Ctrl+Shift+Space on the selection) and the Customize dialog.

use super::*;
use crate::core::convert::{self, Family, Format, Options};
use crate::services::convert::{self as conv, Item};
use crate::ui::dialogs::convert as convert_dialog;

/// Entries in the Convert submenu before Customize.
const MENU_FORMATS: usize = 6;

/// The selected files, when every one of them can be converted.
pub(super) struct Selection {
    items: Vec<Item>,
    families: Vec<Family>,
    exts: Vec<String>,
    bytes: u64,
}

impl Selection {
    fn quick(&self, max: usize) -> Vec<&'static Format> {
        convert::quick_targets(&self.families, &self.exts, max)
    }

    /// "photo.jpg" or "3 files".
    fn what(&self) -> String {
        match self.items.as_slice() {
            [one] => one.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            all => format!("{} files", all.len()),
        }
    }

    /// "3 images · 12.4 MB"
    fn summary(&self) -> String {
        let n = self.items.len();
        let kind = match self.families.as_slice() {
            [Family::Image] => "image",
            [Family::Video] => "video",
            [Family::Audio] => "audio file",
            [Family::Pdf] => "PDF",
            [Family::Text] | [Family::Sheet] | [Family::Slides] => "document",
            _ => "file",
        };
        let kind = if n == 1 { kind.to_string() } else { format!("{kind}s") };
        format!("{n} {kind} · {}", filesystem::human_size(self.bytes as i64))
    }
}

impl Pane {
    pub(super) fn convert_selection(&self) -> Option<Selection> {
        let dir = self.cur_dir()?;
        let infos = self.list.selected_infos();
        if infos.is_empty() {
            return None;
        }
        let mut sel = Selection { items: vec![], families: vec![], exts: vec![], bytes: 0 };
        for i in &infos {
            if filesystem::is_dir(i) {
                return None;
            }
            let family = convert::family_of(i.content_type()?.as_str())?;
            if !sel.families.contains(&family) {
                sel.families.push(family);
            }
            let path = dir.join(i.name());
            sel.exts.push(path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default());
            sel.bytes += i.size().max(0) as u64;
            sel.items.push(Item { path, family });
        }
        (!convert::targets(&sel.families).is_empty()).then_some(sel)
    }

    pub fn can_convert(&self) -> bool {
        self.convert_selection().is_some()
    }

    /// The Convert submenu, or `None` when the selection can't be converted.
    pub(super) fn convert_menu(&self) -> Option<gio::Menu> {
        let sel = self.convert_selection()?;
        let menu = gio::Menu::new();
        let quick = gio::Menu::new();
        for f in sel.quick(MENU_FORMATS) {
            let it = gio::MenuItem::new(Some(&format!("{} · {}", f.label, f.note)), None);
            it.set_action_and_target_value(Some("win.convert-to"), Some(&f.ext.to_variant()));
            quick.append_item(&it);
        }
        menu.append_section(None, &quick);
        let more = gio::Menu::new();
        more.append(Some("Customize…"), Some("win.convert"));
        menu.append_section(None, &more);
        Some(menu)
    }

    /// Open the Customize dialog, with `initial` picked if given.
    pub fn convert_dialog(self: &Rc<Self>, initial: Option<&'static Format>) {
        let (Some(sel), Some(win), Some(here)) = (self.convert_selection(), self.window(), self.cur_dir()) else {
            return;
        };
        let setup = convert_dialog::Setup {
            families: sel.families.clone(),
            exts: sel.exts.clone(),
            summary: sel.summary(),
            initial,
            here,
        };
        let this = self.clone();
        let items = sel.items;
        convert_dialog::show(&win, setup, Rc::new(move |opts, dest| this.start_convert(items.clone(), opts, dest)));
    }

    /// Convert the selection to `ext` with the usual settings.
    pub fn convert_to(self: &Rc<Self>, ext: &str) {
        let (Some(sel), Some(f)) = (self.convert_selection(), convert::format(ext)) else { return };
        self.start_convert(sel.items, Options::new(f), None);
    }

    fn start_convert(self: &Rc<Self>, items: Vec<Item>, opts: Options, dest: Option<PathBuf>) {
        let families: Vec<Family> = items.iter().map(|i| i.family).collect();
        if let Some(pkg) = conv::missing_tool(&families, opts.format) {
            self.env.ops.toast(&format!("Install {pkg} to convert to {}", opts.format.label));
            return;
        }
        let n = items.len();
        let first = items[0].path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let title = if n == 1 { format!("Converting {first}") } else { format!("Converting {n} files") };
        let label = opts.format.label;
        let this = self.clone();
        self.env.ops.run_job_with_progress(
            &title,
            move |cancel, slot| {
                conv::run(&items, &opts, dest.as_deref(), &cancel, &|f, s| {
                    if let Ok(mut g) = slot.lock() {
                        *g = Some((f, s));
                    }
                })
            },
            move |r| {
                if !r.made.is_empty() {
                    this.env.state.undo.push("Convert", UndoAction::TrashCreated(r.made.clone()));
                    if let Some(p) = r.made.iter().find(|p| p.parent() == this.cur_dir().as_deref()) {
                        this.reveal_soon(p.clone());
                    }
                }
                let ok = n - r.failed.len();
                let msg = match (r.cancelled, r.failed.as_slice()) {
                    (true, _) => "Conversion cancelled".to_string(),
                    (false, []) if n == 1 => format!("Converted {first} to {label}"),
                    (false, []) => format!("Converted {n} files to {label}"),
                    (false, [(name, why)]) if n == 1 => format!("Could not convert {name}: {why}"),
                    (false, fails) => {
                        let (name, why) = &fails[0];
                        let who = match fails.len() {
                            1 => name.clone(),
                            more => format!("{name} and {} more", more - 1),
                        };
                        format!("Converted {ok} of {n} files. {who} failed: {why}")
                    }
                };
                this.env.ops.toast(&msg);
            },
        );
    }

    // ---- the wheel ---------------------------------------------------------------

    /// Open the wheel for the selection (Ctrl+Shift+Space): at the pointer
    /// when it is over the files, otherwise in the middle of the view.
    pub fn open_wheel_here(self: &Rc<Self>) {
        let (w, h) = (f64::from(self.stack.width()), f64::from(self.stack.height()));
        let pointer = self.stack.native().and_then(|native| {
            let dev = self.stack.display().default_seat()?.pointer()?;
            let (px, py, _) = native.surface()?.device_position(&dev)?;
            let (nx, ny) = native.surface_transform();
            let p = gtk::graphene::Point::new((px - nx) as f32, (py - ny) as f32);
            let pt = native.compute_point(&self.stack, &p)?;
            let (x, y) = (f64::from(pt.x()), f64::from(pt.y()));
            ((0.0..w).contains(&x) && (0.0..h).contains(&y)).then_some((x, y))
        });
        self.wheel_at.set(pointer.unwrap_or((w / 2.0, h / 2.0)));
        self.open_wheel();
    }

    pub(super) fn open_wheel(self: &Rc<Self>) {
        if self.list.selected_infos().is_empty() {
            return;
        }
        let Some(sel) = self.convert_selection() else {
            self.env.ops.toast("These files can't be converted");
            return;
        };
        let formats = sel.quick(crate::ui::convert_wheel::MAX_ITEMS);
        let (x, y) = self.wheel_at.get();
        let this = self.clone();
        crate::ui::convert_wheel::show(
            self.stack.upcast_ref(),
            x,
            y,
            &sel.what(),
            &formats,
            Rc::new(move |pick| match pick {
                Some(f) => this.convert_to(f.ext),
                None => this.convert_dialog(None),
            }),
        );
    }
}
