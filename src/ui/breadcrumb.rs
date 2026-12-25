use adw::prelude::*;
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
};

/// Clickable path components: a click on a parent goes there, a click on the
/// current folder or beside the crumbs starts typing a path. Rebuilt on every
/// navigation.
pub struct Breadcrumb {
    pub widget: gtk::ScrolledWindow,
    row: gtk::Box,
    on_nav: RefCell<Rc<dyn Fn(PathBuf)>>,
    on_edit: Rc<RefCell<Option<Rc<dyn Fn()>>>>,
}

impl Breadcrumb {
    pub fn new(on_nav: impl Fn(PathBuf) + 'static) -> Self {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        row.add_css_class("fm-crumbs");
        let widget = gtk::ScrolledWindow::new();
        widget.set_child(Some(&row));
        widget.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
        widget.set_hexpand(true);
        widget.add_css_class("fm-crumb-scroll");
        // A focused crumb (the first one, usually) would otherwise scroll itself
        // into view and undo the pinning below.
        if let Some(viewport) = widget.child().and_downcast::<gtk::Viewport>() {
            viewport.set_scroll_to_focus(false);
        }
        // There is no scrollbar, so keep the current folder (the last crumb) in
        // view whenever the content or the width changes: a new path, a split,
        // a resize. Doing it once after `set_path` missed panes that had no
        // final width yet.
        let adj = widget.hadjustment();
        // Moved after the layout pass that reported the change: moving it
        // during that pass is not drawn until something else relayouts.
        let pending = Rc::new(Cell::new(false));
        let pin = move |a: &gtk::Adjustment| {
            if pending.replace(true) {
                return;
            }
            let (a, pending) = (a.clone(), pending.clone());
            gtk::glib::idle_add_local_once(move || {
                pending.set(false);
                a.set_value(a.upper() - a.page_size());
            });
        };
        adj.connect_upper_notify(pin.clone());
        adj.connect_page_size_notify(pin);
        // Crumbs take their own clicks, so this one hears only the space around them.
        widget.set_tooltip_text(Some("Click to type a path (Ctrl+L)"));
        widget.set_cursor_from_name(Some("text"));
        row.set_cursor_from_name(Some("default"));
        row.set_halign(gtk::Align::Start);
        let on_edit: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
        let click = gtk::GestureClick::new();
        let edit = on_edit.clone();
        click.connect_released(move |_, _, _, _| {
            let cb = edit.borrow().clone();
            if let Some(cb) = cb {
                cb();
            }
        });
        widget.add_controller(click);
        Self { widget, row, on_nav: RefCell::new(Rc::new(on_nav)), on_edit }
    }

    /// What starts typing a path.
    pub fn set_on_edit(&self, f: impl Fn() + 'static) {
        *self.on_edit.borrow_mut() = Some(Rc::new(f));
    }

    fn edit_on_click(&self, b: &gtk::Button) {
        b.set_tooltip_text(Some("Click to type a path (Ctrl+L)"));
        let edit = self.on_edit.clone();
        b.connect_clicked(move |_| {
            let cb = edit.borrow().clone();
            if let Some(cb) = cb {
                cb();
            }
        });
    }

    /// Where a click on a crumb goes (for owners built after the crumbs).
    pub fn set_on_nav(&self, on_nav: impl Fn(PathBuf) + 'static) {
        *self.on_nav.borrow_mut() = Rc::new(on_nav);
    }

    fn clear(&self) {
        while let Some(c) = self.row.first_child() {
            self.row.remove(&c);
        }
    }

    /// One current crumb that is not a folder ("Recent").
    pub fn set_label(&self, text: &str) {
        self.clear();
        let b = gtk::Button::with_label(text);
        b.add_css_class("flat");
        b.add_css_class("fm-crumb-current");
        self.edit_on_click(&b);
        self.row.append(&b);
    }

    pub fn set_path(&self, path: &Path) {
        self.clear();
        let mut acc = PathBuf::from("/");
        let mut parts: Vec<(String, PathBuf)> = vec![("/".into(), acc.clone())];
        if crate::core::operations::trash::is_trash(path) {
            // Not a real folder: one crumb.
            parts = vec![("Trash".into(), path.to_path_buf())];
        } else {
            for c in path.components().skip(1) {
                acc.push(c);
                parts.push((c.as_os_str().to_string_lossy().into_owned(), acc.clone()));
            }
        }
        let last = parts.len() - 1;
        for (i, (name, p)) in parts.into_iter().enumerate() {
            if i > 0 {
                let sep = gtk::Image::from_icon_name(crate::application::icons::themed("luma-forward-symbolic"));
                sep.set_pixel_size(10);
                sep.add_css_class("fm-crumb-sep");
                self.row.append(&sep);
            }
            let b = gtk::Button::with_label(&name);
            b.add_css_class("flat");
            if i == last {
                b.add_css_class("fm-crumb-current");
                self.edit_on_click(&b);
            } else {
                b.set_tooltip_text(Some(&p.to_string_lossy()));
                let cb = self.on_nav.borrow().clone();
                b.connect_clicked(move |_| cb(p.clone()));
            }
            self.row.append(&b);
        }
    }
}
