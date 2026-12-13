//! Quick Look's document page: the pages of a PDF one under another, like
//! sheets of paper. Office documents are turned into a PDF first (see
//! `services::document`).
//!
//! Pages are drawn one at a time, only when they scroll near the view, and
//! dropped again once they are far away, so a long document costs no more
//! memory than the few pages around the one being read. Every `load` and
//! `clear` bumps a token and cancels the tools still running for the old file.

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::services::document::{self, DocError, PdfInfo};
use crate::services::thumbnail;

/// Widest page picture drawn, and the most pixels in one.
const MAX_RENDER_W: i32 = 2400;
const MIN_RENDER_W: i32 = 600;
const MAX_RENDER_PX: f64 = 24_000_000.0;

/// What a loaded document reports to Quick Look.
pub struct Loaded {
    pub pages: u32,
    /// The first page's size in points, to shape the window.
    pub first: (f64, f64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Blank,
    Drawing,
    Drawn,
    Failed,
}

struct Page {
    picture: gtk::Picture,
    size: (f64, f64),
    state: Cell<State>,
}

impl Page {
    /// An empty sheet of the page's shape, so the layout is right before it is drawn.
    fn blank(&self) {
        let (w, h) = self.size;
        self.picture.set_paintable(Some(&gdk::Paintable::new_empty(w.round() as i32, h.round() as i32)));
        self.state.set(State::Blank);
    }
}

/// Pixel width to draw a page at: the shown width on this screen, within
/// bounds, and never more than `MAX_RENDER_PX` pixels in all.
fn render_width(shown: i32, scale: i32, (w, h): (f64, f64)) -> i32 {
    let want = (shown.max(1) * scale.max(1)).clamp(MIN_RENDER_W, MAX_RENDER_W);
    let by_area = (MAX_RENDER_PX * w / h).sqrt() as i32;
    want.min(by_area).max(1)
}

pub struct DocumentPreview {
    pub widget: gtk::Stack,
    scroller: gtk::ScrolledWindow,
    column: gtk::Box,
    spinner: gtk::Spinner,
    busy: gtk::Label,
    pages: RefCell<Vec<Page>>,
    pdf: RefCell<Option<PathBuf>>,
    token: Cell<u64>,
    cancel: RefCell<Arc<AtomicBool>>,
    drawing: Cell<bool>,
}

impl DocumentPreview {
    pub fn new() -> Rc<Self> {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 18);
        column.set_margin_top(64);
        column.set_margin_bottom(24);
        column.set_margin_start(24);
        column.set_margin_end(24);
        let clamp = adw::Clamp::builder().maximum_size(900).tightening_threshold(900).child(&column).build();
        // Lay pages out at their natural height: a viewport's default policy
        // gives the column only its minimum, which squeezes shrinkable pictures.
        let viewport = gtk::Viewport::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        viewport.set_vscroll_policy(gtk::ScrollablePolicy::Natural);
        viewport.set_child(Some(&clamp));
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_child(Some(&viewport));
        scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroller.set_vexpand(true);

        let spinner = gtk::Spinner::new();
        spinner.set_size_request(24, 24);
        let busy = gtk::Label::new(None);
        busy.add_css_class("fm-ql-meta");
        let status = gtk::Box::new(gtk::Orientation::Vertical, 10);
        status.set_valign(gtk::Align::Center);
        status.set_halign(gtk::Align::Center);
        status.append(&spinner);
        status.append(&busy);

        let widget = gtk::Stack::new();
        widget.set_transition_type(gtk::StackTransitionType::Crossfade);
        widget.set_transition_duration(140);
        widget.add_named(&status, Some("busy"));
        widget.add_named(&scroller, Some("pages"));
        widget.add_css_class("fm-ql-doc");

        let this = Rc::new(Self {
            widget,
            scroller,
            column,
            spinner,
            busy,
            pages: RefCell::default(),
            pdf: RefCell::default(),
            token: Cell::new(0),
            cancel: RefCell::new(Arc::default()),
            drawing: Cell::new(false),
        });
        let adj = this.scroller.vadjustment();
        let w = Rc::downgrade(&this);
        adj.connect_value_changed(move |_| {
            if let Some(d) = w.upgrade() {
                d.update();
            }
        });
        // The view's height or the document's length changed (window resized, pages laid out).
        let w = Rc::downgrade(&this);
        adj.connect_changed(move |_| {
            if let Some(d) = w.upgrade() {
                d.update();
            }
        });
        this
    }

    /// Drop the pages and stop every tool still working on the old file.
    pub fn clear(&self) {
        self.token.set(self.token.get() + 1);
        self.cancel.replace(Arc::default()).store(true, Ordering::Relaxed);
        self.drawing.set(false);
        self.spinner.stop();
        self.pdf.replace(None);
        self.pages.borrow_mut().clear();
        while let Some(c) = self.column.first_child() {
            self.column.remove(&c);
        }
    }

    /// Show `path` (a PDF, or an office document of type `ct`); `on_ready`
    /// runs once with the page count, or with why it can't be shown.
    pub fn load(self: &Rc<Self>, path: &Path, ct: &str, on_ready: impl FnOnce(Result<Loaded, DocError>) + 'static) {
        self.clear();
        let id = self.token.get();
        let cancel = self.cancel.borrow().clone();
        let office = document::is_office(ct);
        self.busy.set_text(if office { "Preparing preview…" } else { "" });
        self.spinner.start();
        self.widget.set_visible_child_name("busy");
        let (path, this) = (path.to_path_buf(), self.clone());
        glib::spawn_future_local(async move {
            let res = gio::spawn_blocking(move || {
                let pdf = if office { document::office_to_pdf(&path, &cancel)? } else { path };
                let info = document::pdf_info(&pdf, &cancel)?;
                Ok((pdf, info))
            })
            .await
            .unwrap_or_else(|_| Err(DocError::Failed("the preview stopped unexpectedly".into())));
            if this.token.get() != id {
                return;
            }
            this.spinner.stop();
            on_ready(res.map(|(pdf, info)| {
                this.show_pages(pdf, &info);
                Loaded { pages: info.pages, first: info.sizes[0] }
            }));
        });
    }

    fn show_pages(self: &Rc<Self>, pdf: PathBuf, info: &PdfInfo) {
        self.pdf.replace(Some(pdf));
        let mut pages = self.pages.borrow_mut();
        for &size in &info.sizes {
            let picture = gtk::Picture::new();
            picture.set_can_shrink(true);
            picture.set_content_fit(gtk::ContentFit::Contain);
            picture.add_css_class("fm-ql-page");
            let page = Page { picture, size, state: Cell::new(State::Blank) };
            page.blank();
            self.column.append(&page.picture);
            pages.push(page);
        }
        if info.pages as usize > info.sizes.len() {
            let more = gtk::Label::new(Some(&format!(
                "Showing the first {} of {} pages. Open the document to see them all.",
                info.sizes.len(),
                info.pages
            )));
            more.add_css_class("fm-ql-meta");
            more.set_wrap(true);
            more.set_justify(gtk::Justification::Center);
            self.column.append(&more);
        }
        drop(pages);
        self.scroller.vadjustment().set_value(0.0);
        self.widget.set_visible_child_name("pages");
        // Pages have no place on screen until the next layout.
        let w = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(d) = w.upgrade() {
                d.update();
            }
        });
    }

    /// Where a page sits relative to the view's top, and its height.
    fn place(&self, page: &Page) -> Option<(f32, f32)> {
        page.picture.compute_bounds(&self.scroller).map(|b| (b.y(), b.height()))
    }

    /// Release pages that are far away, then draw the next one that is near.
    fn update(self: &Rc<Self>) {
        let view = self.scroller.height() as f32;
        if view <= 0.0 || self.pdf.borrow().is_none() {
            return;
        }
        for p in self.pages.borrow().iter() {
            if p.state.get() == State::Drawn
                && let Some((y, h)) = self.place(p)
                && (y + h < -3.0 * view || y > 4.0 * view)
            {
                p.blank();
            }
        }
        self.draw_next();
    }

    fn draw_next(self: &Rc<Self>) {
        if self.drawing.get() {
            return;
        }
        let view = self.scroller.height() as f32;
        // Pages in view first, then those within a screen of it; top to bottom.
        let next = {
            let pages = self.pages.borrow();
            pages
                .iter()
                .enumerate()
                .filter(|(_, p)| p.state.get() == State::Blank)
                .filter_map(|(i, p)| {
                    let (y, h) = self.place(p)?;
                    let in_view = y + h >= 0.0 && y <= view;
                    let near = y + h >= -view && y <= 2.0 * view;
                    near.then_some((!in_view, i))
                })
                .min()
                .map(|(_, i)| (i, pages[i].size))
        };
        let (Some((i, size)), Some(pdf)) = (next, self.pdf.borrow().clone()) else { return };
        let width = render_width(self.column.width(), self.widget.scale_factor(), size);
        let longest = width.max((width as f64 * size.1 / size.0).ceil() as i32);
        self.pages.borrow()[i].state.set(State::Drawing);
        self.drawing.set(true);
        let (id, cancel, this) = (self.token.get(), self.cancel.borrow().clone(), self.clone());
        glib::spawn_future_local(async move {
            let png = gio::spawn_blocking(move || document::render_page(&pdf, i as u32 + 1, width, &cancel)).await;
            let texture = match png {
                Ok(Ok(bytes)) => thumbnail::texture_from_bytes(bytes, longest).await,
                _ => None,
            };
            if this.token.get() != id {
                return;
            }
            this.drawing.set(false);
            if let Some(page) = this.pages.borrow().get(i) {
                match texture {
                    Some(t) => {
                        page.picture.set_paintable(Some(&t));
                        page.state.set(State::Drawn);
                    }
                    None => page.state.set(State::Failed),
                }
            }
            this.update();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_drawn_sharp_but_bounded() {
        let a4 = (595.0, 842.0);
        assert_eq!(render_width(700, 1, a4), 700);
        assert_eq!(render_width(700, 2, a4), 1400, "sharp on a HiDPI screen");
        assert_eq!(render_width(100, 1, a4), MIN_RENDER_W);
        assert_eq!(render_width(2000, 2, a4), MAX_RENDER_W);
        // A long receipt is drawn narrower so it stays within the pixel budget.
        let w = render_width(700, 2, (200.0, 8000.0));
        assert!(w < 1400 && (w as f64) * (w as f64 * 40.0) <= MAX_RENDER_PX);
    }
}
