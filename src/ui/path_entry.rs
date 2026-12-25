//! The typed side of the path bar: an entry that suggests folders while you
//! type. The main window and the Open and Save dialogs share it.

use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
};

use crate::application::icons::themed;
use crate::core::filesystem::natural_cmp;
use crate::ui::motion;

/// Suggestions shown at once.
const SHOWN: usize = 8;
/// Entries read from one folder before giving up on finding better ones.
const MAX_READ: usize = 20_000;

/// Turn what was typed in the location bar into a path: `~` is the home
/// folder, `file://` URIs are accepted, and relative paths are taken from `cwd`.
pub fn resolve_location(text: &str, cwd: Option<&Path>) -> PathBuf {
    let t = text.trim();
    if t.starts_with("file://")
        && let Some(p) = gio::File::for_uri(t).path()
    {
        return p;
    }
    let home = glib::home_dir;
    let p = match t.strip_prefix('~') {
        Some("") => home(),
        Some(rest) if rest.starts_with('/') => home().join(rest.trim_start_matches('/')),
        _ => PathBuf::from(t),
    };
    match cwd {
        Some(c) if p.is_relative() => c.join(p),
        _ => p,
    }
}

/// `~/Doc` is `~/` and `Doc`: the folder to look in and the name being typed.
fn split_typed(text: &str) -> (&str, &str) {
    match text.rfind('/') {
        Some(i) => text.split_at(i + 1),
        None => ("", text),
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Suggestion {
    name: String,
    dir: bool,
}

/// Entries of `dir` whose name has `typed` in it, those that start with it
/// first. Hidden ones only once a dot is typed. Reads the disk.
fn suggest(dir: &Path, typed: &str, files: bool) -> Vec<Suggestion> {
    let q = typed.to_lowercase();
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut found: Vec<(bool, Suggestion)> = rd
        .take(MAX_READ)
        .flatten()
        .filter_map(|e| {
            // A name that isn't UTF-8 can't be typed.
            let name = e.file_name().into_string().ok()?;
            let low = name.to_lowercase();
            if (name.starts_with('.') && !q.starts_with('.')) || !low.contains(&q) {
                return None;
            }
            let kind = e.file_type().ok()?;
            let dir = kind.is_dir() || kind.is_symlink() && e.path().is_dir();
            (dir || files).then(|| (!low.starts_with(&q), Suggestion { name, dir }))
        })
        .collect();
    found.sort_by(|(a, x), (b, y)| a.cmp(b).then(y.dir.cmp(&x.dir)).then_with(|| natural_cmp(&x.name, &y.name)));
    found.into_iter().map(|(_, s)| s).take(SHOWN).collect()
}

/// Where typed text leads and how to leave the entry again.
pub struct Hooks {
    /// The folder relative paths start from.
    pub cwd: Box<dyn Fn() -> Option<PathBuf>>,
    pub go: Box<dyn Fn(PathBuf)>,
    /// Focus moved elsewhere, or (`true`) Escape was pressed.
    pub leave: Box<dyn Fn(bool)>,
}

pub struct PathEntry {
    pub entry: gtk::Entry,
    pop: gtk::Popover,
    list: gtk::ListBox,
    shown: RefCell<Vec<Suggestion>>,
    /// Counts lookups, so a slow one can't replace a newer one's answer.
    run: Cell<u64>,
    /// Suggest files too, not only folders.
    files: bool,
    hooks: RefCell<Option<Rc<Hooks>>>,
    /// The window hears clicks beside the entry (see `watch_clicks`).
    watching: Cell<bool>,
}

impl PathEntry {
    pub fn new(files: bool) -> Rc<Self> {
        let entry = gtk::Entry::new();
        entry.set_hexpand(true);
        entry.set_placeholder_text(Some("Type a path, e.g. ~/Documents"));
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.add_css_class("fm-paths");
        let pop = gtk::Popover::new();
        pop.set_child(Some(&list));
        pop.set_has_arrow(false);
        pop.set_autohide(false);
        // Typing goes on while the suggestions are open.
        pop.set_can_focus(false);
        pop.set_position(gtk::PositionType::Bottom);
        pop.set_halign(gtk::Align::Start);
        pop.add_css_class("fm-menu");
        pop.set_parent(&entry);
        motion::pop_in(&pop);
        let p = pop.clone();
        entry.connect_destroy(move |_| p.unparent());

        let this = Rc::new(Self {
            entry,
            pop,
            list,
            shown: RefCell::default(),
            run: Cell::new(0),
            files,
            hooks: RefCell::default(),
            watching: Cell::new(false),
        });
        this.wire();
        this
    }

    pub fn set_hooks(&self, hooks: Hooks) {
        *self.hooks.borrow_mut() = Some(Rc::new(hooks));
    }

    fn hooks(&self) -> Option<Rc<Hooks>> {
        self.hooks.borrow().clone()
    }

    /// Start typing: `path` is there to edit, and selected, so typing or
    /// pasting replaces it.
    pub fn begin(self: &Rc<Self>, path: Option<&Path>) {
        self.watch_clicks();
        let text = path.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        self.entry.remove_css_class("error");
        self.entry.set_text(&text);
        self.entry.grab_focus();
        self.entry.select_region(0, -1);
        self.close();
    }

    /// A click anywhere else ends typing, also on empty space, which takes no
    /// focus and so would leave the entry open.
    fn watch_clicks(self: &Rc<Self>) {
        let Some(root) = self.entry.root().and_downcast::<gtk::Window>().filter(|_| !self.watching.replace(true))
        else {
            return;
        };
        let click = gtk::GestureClick::new();
        click.set_button(0);
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let w = Rc::downgrade(self);
        click.connect_pressed(move |g, _, x, y| {
            let (Some(t), Some(root)) = (w.upgrade(), g.widget()) else { return };
            // Clicks on the suggestions come from a surface of their own.
            let here = g.current_event().and_then(|e| e.surface()) == root.native().and_then(|n| n.surface());
            let inside =
                root.pick(x, y, gtk::PickFlags::DEFAULT).is_some_and(|h| h == t.entry || h.is_ancestor(&t.entry));
            if here && !inside && t.entry.is_mapped() && t.typing() {
                t.close();
                if let Some(h) = t.hooks() {
                    (h.leave)(false);
                }
            }
        });
        root.add_controller(click);
    }

    /// The path that was entered leads nowhere.
    pub fn reject(&self) {
        self.close();
        self.entry.add_css_class("error");
        motion::play(&self.entry, "fm-play-shake");
    }

    /// Put the suggestions away and forget lookups under way.
    pub fn close(&self) {
        self.run.set(self.run.get() + 1);
        self.shown.borrow_mut().clear();
        self.pop.popdown();
    }

    fn typing(&self) -> bool {
        self.entry.state_flags().contains(gtk::StateFlags::FOCUS_WITHIN)
    }

    fn wire(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        self.entry.connect_changed(move |e| {
            e.remove_css_class("error");
            if let Some(t) = w.upgrade().filter(|t| t.typing()) {
                t.look_up();
            }
        });
        let w = Rc::downgrade(self);
        self.entry.connect_activate(move |e| {
            let Some(t) = w.upgrade() else { return };
            // A suggestion picked with the arrows is what Enter means.
            if let Some(i) = t.list.selected_row().filter(|_| t.pop.is_visible()).map(|r| r.index()) {
                return t.pick(i);
            }
            let Some(h) = t.hooks() else { return };
            let to = resolve_location(&e.text(), (h.cwd)().as_deref());
            t.close();
            (h.go)(to);
        });

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let w = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            use gtk::gdk::Key;
            let Some(t) = w.upgrade() else { return glib::Propagation::Proceed };
            let open = t.pop.is_visible();
            match key {
                Key::Escape => {
                    t.close();
                    if let Some(h) = t.hooks() {
                        (h.leave)(true);
                    }
                }
                Key::Down if open => t.step(1),
                Key::Up if open => t.step(-1),
                Key::Down => t.look_up(),
                Key::Tab if open => t.complete(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.entry.add_controller(keys);

        // Clicking away goes back to the breadcrumbs. Another window coming
        // to the front does not: the entry still has this window's focus.
        let focus = gtk::EventControllerFocus::new();
        let w = Rc::downgrade(self);
        focus.connect_leave(move |_| {
            let w = w.clone();
            glib::idle_add_local_once(move || {
                let Some(t) = w.upgrade() else { return };
                let kept = t.entry.root().and_then(|r| r.focus()).is_some_and(|f| f.is_ancestor(&t.entry));
                t.close();
                if !kept && let Some(h) = t.hooks() {
                    (h.leave)(false);
                }
            });
        });
        self.entry.add_controller(focus);

        // By hand, as activating a row would move the focus to it.
        let click = gtk::GestureClick::new();
        let w = Rc::downgrade(self);
        click.connect_released(move |_, _, _, y| {
            if let Some(t) = w.upgrade()
                && let Some(row) = t.list.row_at_y(y as i32)
            {
                t.pick(row.index());
            }
        });
        self.list.add_controller(click);
    }

    fn step(&self, by: i32) {
        let n = self.shown.borrow().len() as i32;
        let next = match self.list.selected_row() {
            Some(r) => (r.index() + by).rem_euclid(n.max(1)),
            None if by > 0 => 0,
            None => n - 1,
        };
        self.list.select_row(self.list.row_at_index(next).as_ref());
    }

    /// The typed text with its last part replaced by suggestion `i`.
    fn completed(&self, i: i32) -> Option<(String, bool)> {
        let s = self.shown.borrow().get(usize::try_from(i).ok()?)?.clone();
        let text = self.entry.text();
        let slash = if s.dir { "/" } else { "" };
        Some((format!("{}{}{slash}", split_typed(&text).0, s.name), s.dir))
    }

    /// Tab: write the suggestion out and go on typing below it.
    fn complete(&self) {
        let i = self.list.selected_row().map_or(0, |r| r.index());
        if let Some((text, _)) = self.completed(i) {
            self.entry.set_text(&text);
            self.entry.set_position(-1);
        }
    }

    fn pick(&self, i: i32) {
        let (Some((text, _)), Some(h)) = (self.completed(i), self.hooks()) else { return };
        let to = resolve_location(&text, (h.cwd)().as_deref());
        self.close();
        (h.go)(to);
    }

    fn look_up(self: &Rc<Self>) {
        let run = self.run.get() + 1;
        self.run.set(run);
        let Some(h) = self.hooks() else { return };
        let text = self.entry.text().to_string();
        if text.trim().is_empty() || text.starts_with("file://") || text == "~" {
            return self.close();
        }
        let (dir, typed) = split_typed(&text);
        let cwd = (h.cwd)();
        let dir = if dir.is_empty() { cwd } else { Some(resolve_location(dir, cwd.as_deref())) };
        let Some(dir) = dir else { return self.close() };
        let (typed, files, w) = (typed.to_string(), self.files, Rc::downgrade(self));
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(move || suggest(&dir, &typed, files)).await.unwrap_or_default();
            if let Some(t) = w.upgrade().filter(|t| t.run.get() == run && t.typing()) {
                t.show(found);
            }
        });
    }

    fn show(&self, found: Vec<Suggestion>) {
        // The one thing left to suggest is what already stands there.
        let text = self.entry.text();
        let typed = split_typed(&text).1;
        if found.is_empty() || matches!(found.as_slice(), [one] if !one.dir && one.name == typed) {
            return self.close();
        }
        if *self.shown.borrow() == found && self.pop.is_visible() {
            return;
        }
        self.list.remove_all();
        for s in &found {
            let b = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            let icon = if s.dir { "luma-folder-symbolic" } else { "luma-documents-symbolic" };
            b.append(&gtk::Image::from_icon_name(themed(icon)));
            let l = gtk::Label::new(Some(&s.name));
            l.set_xalign(0.0);
            l.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            l.set_max_width_chars(48);
            b.append(&l);
            let row = gtk::ListBoxRow::new();
            row.set_child(Some(&b));
            self.list.append(&row);
        }
        self.list.unselect_all();
        *self.shown.borrow_mut() = found;
        if self.pop.is_visible() {
            self.pop.present();
        } else {
            self.pop.set_width_request(self.entry.width().clamp(240, 420));
            self.pop.popup();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_bar_paths() {
        let home = gtk::glib::home_dir();
        let cwd = Path::new("/srv/data");
        assert_eq!(resolve_location("~", Some(cwd)), home);
        assert_eq!(resolve_location(" ~/Documents ", Some(cwd)), home.join("Documents"));
        assert_eq!(resolve_location("/etc", Some(cwd)), PathBuf::from("/etc"));
        assert_eq!(resolve_location("sub/dir", Some(cwd)), cwd.join("sub/dir"));
        assert_eq!(resolve_location("file:///tmp/a%20b", Some(cwd)), PathBuf::from("/tmp/a b"));
        // "~user" is not expanded; it is just a relative name.
        assert_eq!(resolve_location("~bob", Some(cwd)), cwd.join("~bob"));
    }

    #[test]
    fn typed_text_splits_at_the_last_slash() {
        assert_eq!(split_typed("~/Doc"), ("~/", "Doc"));
        assert_eq!(split_typed("/mnt/"), ("/mnt/", ""));
        assert_eq!(split_typed("src"), ("", "src"));
    }

    #[test]
    fn suggestions_are_ranked() {
        let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-tmp/path-entry");
        let _ = std::fs::remove_dir_all(&d);
        for n in ["Movies", "Old movies", "movie 10", "movie 2", "Music", ".movies"] {
            std::fs::create_dir_all(d.join(n)).unwrap();
        }
        std::fs::write(d.join("movie.txt"), "").unwrap();
        std::os::unix::fs::symlink(d.join("Music"), d.join("movie link")).unwrap();
        let names = |q: &str, files| suggest(&d, q, files).into_iter().map(|s| s.name).collect::<Vec<_>>();
        assert_eq!(names("MOVIE", false), ["movie 2", "movie 10", "movie link", "Movies", "Old movies"]);
        // Files come after the folders that match as well.
        assert_eq!(names("movie", true)[4], "movie.txt");
        assert_eq!(names(".mo", false), [".movies"]);
        assert!(names("nothing", true).is_empty());
        assert!(suggest(&d.join("gone"), "", true).is_empty());
    }
}
