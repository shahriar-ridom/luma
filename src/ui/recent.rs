//! The Recent popover in the header: folders you visited and files you
//! opened, each on its own tab, grouped by day, newest first.
//!
//! Built every time it opens so it is current. Entries that no longer exist
//! are dropped, after checking off the main thread (a stale network mount
//! can take a while to answer).

use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use crate::application::{icons::themed, state::AppState};

const SHOWN: usize = 30;

/// The day group an entry falls in, relative to `now`.
pub fn day_group(when: &glib::DateTime, now: &glib::DateTime) -> &'static str {
    let days = |d: &glib::DateTime| glib::DateTime::from_local(d.year(), d.month(), d.day_of_month(), 0, 0, 0.0).ok();
    let (Some(a), Some(b)) = (days(when), days(now)) else { return "Earlier" };
    match b.difference(&a).as_days() {
        i64::MIN..=0 => "Today",
        1 => "Yesterday",
        2..=6 => "This week",
        _ => "Earlier",
    }
}

/// "14:20" today, "Mon" this week, "3 Nov" this year, "3 Nov 2025" before.
pub fn short_time(when: &glib::DateTime, now: &glib::DateTime) -> String {
    let fmt = match day_group(when, now) {
        "Today" | "Yesterday" => "%H:%M",
        "This week" => "%a",
        _ if when.year() == now.year() => "%e %b",
        _ => "%e %b %Y",
    };
    when.format(fmt).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// `/home/me/Documents` as `~/Documents`.
pub fn tilde(p: &Path) -> String {
    let home = glib::home_dir();
    match p.strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

fn display_name(p: &Path) -> String {
    if p == glib::home_dir() {
        return "Home".into();
    }
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into())
}

fn row(path: &Path, when: &glib::DateTime, now: &glib::DateTime, folder: bool) -> gtk::Button {
    let icon = if folder {
        gtk::Image::from_icon_name(themed("luma-folder-symbolic"))
    } else {
        let mime = gio::content_type_guess(Some(path), None::<&[u8]>).0;
        gtk::Image::from_gicon(&crate::core::filesystem::icon_for(&mime, false))
    };
    icon.set_pixel_size(20);
    icon.add_css_class("fm-recent-icon");
    let name = gtk::Label::new(Some(&display_name(path)));
    name.set_xalign(0.0);
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    name.add_css_class("fm-recent-name");
    let place = gtk::Label::new(Some(&tilde(path.parent().unwrap_or(path))));
    place.set_xalign(0.0);
    place.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    place.add_css_class("fm-recent-path");
    let text = gtk::Box::new(gtk::Orientation::Vertical, 1);
    text.set_hexpand(true);
    text.set_valign(gtk::Align::Center);
    text.append(&name);
    text.append(&place);
    let time = gtk::Label::new(Some(&short_time(when, now)));
    time.add_css_class("fm-recent-time");
    time.set_valign(gtk::Align::Center);
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    b.append(&icon);
    b.append(&text);
    b.append(&time);
    let btn = gtk::Button::new();
    btn.add_css_class("flat");
    btn.add_css_class("fm-recent-row");
    btn.set_child(Some(&b));
    btn.set_tooltip_text(Some(&path.to_string_lossy()));
    btn
}

fn empty(title: &str, body: &str) -> gtk::Box {
    let icon = gtk::Image::from_icon_name(themed("luma-history-symbolic"));
    icon.set_pixel_size(32);
    icon.add_css_class("fm-recent-empty-icon");
    let t = gtk::Label::new(Some(title));
    t.add_css_class("fm-recent-empty-title");
    let d = gtk::Label::new(Some(body));
    d.add_css_class("fm-recent-path");
    d.set_wrap(true);
    d.set_justify(gtk::Justification::Center);
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    b.set_margin_top(28);
    b.set_margin_bottom(28);
    b.append(&icon);
    b.append(&t);
    b.append(&d);
    b
}

/// Fill `list` with `items`, grouped by day.
fn fill(list: &gtk::Box, items: Vec<(PathBuf, i64)>, folder: bool, pop: &gtk::Popover, open: Rc<dyn Fn(PathBuf)>) {
    while let Some(c) = list.first_child() {
        list.remove(&c);
    }
    if items.is_empty() {
        list.append(&if folder {
            empty("No recent folders", "Folders you visit show up here.")
        } else {
            empty("No recent files", "Files you open from Luma show up here.")
        });
        return;
    }
    let Ok(now) = glib::DateTime::now_local() else { return };
    let mut last = "";
    for (p, ms) in items {
        let Some(when) = glib::DateTime::from_unix_local(ms / 1000).ok() else { continue };
        let g = day_group(&when, &now);
        if g != last {
            let l = gtk::Label::new(Some(g));
            l.add_css_class("fm-section");
            l.set_xalign(0.0);
            l.set_margin_start(10);
            l.set_margin_top(if last.is_empty() { 2 } else { 10 });
            l.set_margin_bottom(2);
            list.append(&l);
            last = g;
        }
        let b = row(&p, &when, &now, folder);
        let (pop, open) = (pop.clone(), open.clone());
        b.connect_clicked(move |_| {
            pop.popdown();
            open(p.clone());
        });
        list.append(&b);
    }
}

/// The popover; `open_folder` and `open_file` act on a picked entry.
pub fn popover(state: Rc<AppState>, open_folder: Rc<dyn Fn(PathBuf)>, open_file: Rc<dyn Fn(PathBuf)>) -> gtk::Popover {
    let pop = gtk::Popover::new();
    pop.add_css_class("fm-recent");
    crate::ui::motion::pop_in(&pop);

    let folders_btn = gtk::ToggleButton::with_label("Folders");
    let files_btn = gtk::ToggleButton::with_label("Files");
    files_btn.set_group(Some(&folders_btn));
    folders_btn.set_active(true);
    let seg = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    seg.add_css_class("fm-seg");
    seg.add_css_class("fm-seg-text");
    seg.append(&folders_btn);
    seg.append(&files_btn);
    let clear = gtk::Button::with_label("Clear");
    clear.add_css_class("flat");
    clear.add_css_class("fm-recent-clear");
    clear.set_tooltip_text(Some("Forget this list"));
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    head.add_css_class("fm-recent-head");
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    head.append(&seg);
    head.append(&spacer);
    head.append(&clear);

    let folders = gtk::Box::new(gtk::Orientation::Vertical, 1);
    let files = gtk::Box::new(gtk::Orientation::Vertical, 1);
    for l in [&folders, &files] {
        let loading = gtk::Label::new(Some("Loading…"));
        loading.add_css_class("fm-recent-path");
        loading.set_margin_top(20);
        loading.set_margin_bottom(20);
        l.append(&loading);
    }
    let scroll = |c: &gtk::Box| {
        let sw = gtk::ScrolledWindow::new();
        sw.set_child(Some(c));
        sw.set_hscrollbar_policy(gtk::PolicyType::Never);
        sw.set_propagate_natural_height(true);
        sw.set_max_content_height(440);
        sw
    };
    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::SlideLeftRight);
    stack.set_transition_duration(200);
    stack.set_vhomogeneous(false);
    stack.set_interpolate_size(true);
    stack.add_named(&scroll(&folders), Some("folders"));
    stack.add_named(&scroll(&files), Some("files"));
    let s = stack.clone();
    folders_btn.connect_toggled(move |b| {
        if b.is_active() {
            s.set_visible_child_name("folders");
        }
    });
    let s = stack.clone();
    files_btn.connect_toggled(move |b| {
        if b.is_active() {
            s.set_visible_child_name("files");
        }
    });

    let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
    col.set_width_request(360);
    col.append(&head);
    col.append(&stack);
    pop.set_child(Some(&col));

    let load = {
        let (state, pop, folders, files) = (state.clone(), pop.clone(), folders.clone(), files.clone());
        Rc::new(move || {
            let f = state.db.recent_locations_timed(SHOWN * 2).unwrap_or_default();
            let g = state.db.recent_files_timed(SHOWN * 2).unwrap_or_default();
            let (pop, folders, files, of, oi) =
                (pop.clone(), folders.clone(), files.clone(), open_folder.clone(), open_file.clone());
            glib::spawn_future_local(async move {
                let (f, g) = gio::spawn_blocking(move || {
                    let f: Vec<_> = f.into_iter().filter(|(p, _)| p.is_dir()).take(SHOWN).collect();
                    let g: Vec<_> = g.into_iter().filter(|(p, _)| p.is_file()).take(SHOWN).collect();
                    (f, g)
                })
                .await
                .unwrap_or_default();
                fill(&folders, f, true, &pop, of);
                fill(&files, g, false, &pop, oi);
            });
        })
    };
    load();
    let (st, fb, l) = (state, folders_btn, load);
    clear.connect_clicked(move |_| {
        let _ = if fb.is_active() { st.db.clear_recent_locations() } else { st.db.clear_recent_files() };
        l();
    });
    pop
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i32, m: i32, d: i32, h: i32) -> glib::DateTime {
        glib::DateTime::from_local(y, m, d, h, 0, 0.0).unwrap()
    }

    #[test]
    fn days_are_grouped() {
        let now = at(2026, 12, 14, 9);
        assert_eq!(day_group(&at(2026, 12, 14, 1), &now), "Today");
        assert_eq!(day_group(&at(2026, 12, 13, 23), &now), "Yesterday");
        assert_eq!(day_group(&at(2026, 12, 9, 12), &now), "This week");
        assert_eq!(day_group(&at(2026, 11, 2, 12), &now), "Earlier");
        // A clock that moved backwards still counts as today.
        assert_eq!(day_group(&at(2026, 12, 15, 1), &now), "Today");
    }

    #[test]
    fn times_shorten_with_age() {
        let now = at(2026, 12, 14, 9);
        assert_eq!(short_time(&at(2026, 12, 14, 7), &now), "07:00");
        // Month names follow the locale; the year shows only for past years.
        assert!(!short_time(&at(2026, 11, 3, 7), &now).contains("2026"));
        assert!(short_time(&at(2025, 11, 3, 7), &now).ends_with("2025"));
    }

    #[test]
    fn home_is_abbreviated() {
        let h = glib::home_dir();
        assert_eq!(tilde(&h), "~");
        assert_eq!(tilde(&h.join("Documents")), "~/Documents");
        assert_eq!(tilde(Path::new("/etc")), "/etc");
    }
}
