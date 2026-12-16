//! Settings: one place for everything Luma lets you choose.
//!
//! - General: default apps, how folders open, the terminal.
//! - Appearance: light or dark, icon pack.
//! - Shortcuts: every rebindable key.
//! - Extensions: custom actions and plugins.
//!
//! Choices that also live in menus (style, icon pack, Git status) go through
//! the window's stateful actions, so the menus and this page never disagree.

use adw::prelude::*;
use gtk::glib;
use std::{cell::Cell, rc::Rc};

use crate::application::state::AppState;
use crate::settings::persistence;
use crate::ui::default_app::{self, ChooserResult};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    General,
    Appearance,
    Shortcuts,
    Extensions,
}

impl Page {
    fn name(self) -> &'static str {
        match self {
            Page::General => "general",
            Page::Appearance => "appearance",
            Page::Shortcuts => "shortcuts",
            Page::Extensions => "extensions",
        }
    }
}

const VIEWS: [(&str, &str); 4] = [("grid", "Icons"), ("list", "List"), ("column", "Columns"), ("gallery", "Gallery")];

/// Show the new view or hidden-files choice in every open window.
fn apply_browsing_everywhere(parent: &gtk::Window, view: Option<&str>, hidden: Option<bool>) {
    let Some(app) = parent.application() else { return };
    for w in app.windows() {
        if let Some(fw) = w.downcast_ref::<crate::ui::window::FmWindow>() {
            fw.apply_browsing(view, hidden);
        }
    }
}

/// Re-read shortcuts in every window (and the global menu's hints).
fn apply_shortcuts_everywhere(parent: &gtk::Window) {
    let Some(app) = parent.application() else { return };
    for w in app.windows() {
        if let Some(fw) = w.downcast_ref::<crate::ui::window::FmWindow>() {
            fw.apply_shortcuts();
        }
    }
}

fn group(title: &str, description: Option<&str>) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::new();
    g.set_title(title);
    g.set_description(description);
    g
}

/// A small line under a group that reports what just happened.
fn note() -> gtk::Label {
    let l = gtk::Label::new(None);
    l.set_xalign(0.0);
    l.set_wrap(true);
    l.add_css_class("fm-settings-note");
    l.set_visible(false);
    l
}

fn say(l: &gtk::Label, text: &str, error: bool) {
    l.set_text(text);
    l.set_visible(!text.is_empty());
    if error { l.add_css_class("error") } else { l.remove_css_class("error") }
}

fn general(parent: &gtk::Window, state: &Rc<AppState>) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::new();
    page.set_title("General");
    page.set_name(Some(Page::General.name()));
    page.set_icon_name(Some(crate::application::icons::themed("luma-options-symbolic")));

    // ---- default apps ----
    let apps = group("Default apps", Some("What other apps use when they open folders or ask you for a file."));
    let fm = adw::SwitchRow::new();
    fm.set_title("Default file manager");
    fm.set_subtitle("Folders and “Show in folder” open in Luma");
    let chooser = adw::SwitchRow::new();
    chooser.set_title("Open and Save dialogs");
    chooser.set_subtitle("Apps pick and save files in Luma’s window");
    for r in [&fm, &chooser] {
        r.set_sensitive(false);
        apps.add(r);
    }
    let apps_note = note();
    apps.add(&apps_note);
    page.add(&apps);

    // Read the current state off the main thread, then follow the switches.
    let syncing = Rc::new(Cell::new(true));
    {
        let (fm, chooser, syncing) = (fm.clone(), chooser.clone(), syncing.clone());
        glib::spawn_future_local(async move {
            let s = default_app::status().await;
            fm.set_active(s.file_manager);
            chooser.set_active(s.chooser);
            if !s.portal_installed && !s.chooser {
                chooser.set_subtitle("Apps pick and save files in Luma’s window. Needs a one-time setup.");
            }
            fm.set_sensitive(true);
            chooser.set_sensitive(true);
            syncing.set(false);
        });
    }
    {
        let (st, n, syncing) = (state.clone(), apps_note.clone(), syncing.clone());
        fm.connect_active_notify(move |row| {
            if syncing.get() {
                return;
            }
            let (st, n, row, syncing, on) = (st.clone(), n.clone(), row.clone(), syncing.clone(), row.is_active());
            row.set_sensitive(false);
            persistence::set_flag(&st.db, default_app::OFFERED, "1");
            glib::spawn_future_local(async move {
                match default_app::set_file_manager(&st, on).await {
                    Ok(()) => say(
                        &n,
                        if on {
                            "Folders now open in Luma."
                        } else {
                            "Folders open in your previous file manager again."
                        },
                        false,
                    ),
                    Err(e) => {
                        say(&n, &e, true);
                        syncing.set(true);
                        row.set_active(!on);
                        syncing.set(false);
                    }
                }
                row.set_sensitive(true);
            });
        });
    }
    {
        let (p, n, syncing) = (parent.clone(), apps_note.clone(), syncing.clone());
        chooser.connect_active_notify(move |row| {
            if syncing.get() {
                return;
            }
            let (p, n, row, syncing, on) = (p.clone(), n.clone(), row.clone(), syncing.clone(), row.is_active());
            row.set_sensitive(false);
            glib::spawn_future_local(async move {
                let undo = |syncing: &Cell<bool>| {
                    syncing.set(true);
                    row.set_active(!on);
                    syncing.set(false);
                };
                match default_app::set_chooser(&p, on).await {
                    Ok(ChooserResult::Done { relogin }) => {
                        row.set_subtitle("Apps pick and save files in Luma’s window");
                        let msg = match (on, relogin) {
                            (true, true) => "Sign out and back in to finish. Apps that were already open use Luma after they restart.",
                            (true, false) => "Apps opened from now on use Luma for Open and Save. Restart apps that were already open.",
                            (false, true) => "Your desktop’s own dialogs return after you sign out and back in.",
                            (false, false) => "Apps use your desktop’s own dialogs again.",
                        };
                        say(&n, msg, false);
                    }
                    Ok(ChooserResult::Declined) => {
                        undo(&syncing);
                        say(&n, "", false);
                    }
                    Err(e) => {
                        undo(&syncing);
                        say(&n, &e, true);
                    }
                }
                row.set_sensitive(true);
            });
        });
    }

    // ---- browsing ----
    let browse = group("Browsing", None);
    let view = adw::ComboRow::new();
    view.set_title("Default view");
    view.set_model(Some(&gtk::StringList::new(&VIEWS.map(|(_, l)| l))));
    view.set_selected(VIEWS.iter().position(|(v, _)| *v == state.prefs.view()).unwrap_or(1) as u32);
    let (st, p) = (state.clone(), parent.clone());
    view.connect_selected_notify(move |r| {
        if let Some((v, _)) = VIEWS.get(r.selected() as usize) {
            persistence::save_view(&st.db, &st.prefs, v);
            apply_browsing_everywhere(&p, Some(v), None);
        }
    });
    browse.add(&view);
    let hidden = adw::SwitchRow::new();
    hidden.set_title("Show hidden files");
    hidden.set_subtitle("Names starting with a dot, and backups");
    hidden.set_active(*state.prefs.show_hidden.borrow());
    let (st, p) = (state.clone(), parent.clone());
    hidden.connect_active_notify(move |r| {
        persistence::save_hidden(&st.db, &st.prefs, r.is_active());
        apply_browsing_everywhere(&p, None, Some(r.is_active()));
    });
    browse.add(&hidden);
    let git = adw::SwitchRow::new();
    git.set_title("Git status");
    git.set_subtitle("Mark changed files inside repositories");
    git.set_active(state.prefs.git_enabled());
    let (st, p) = (state.clone(), parent.clone());
    git.connect_active_notify(move |r| {
        if st.prefs.git_enabled() != r.is_active() {
            gtk::prelude::WidgetExt::activate_action(&p, "win.git-enabled", None).ok();
        }
    });
    browse.add(&git);
    page.add(&browse);

    // ---- terminal ----
    let term_group = group("Terminal", None);
    let term = adw::EntryRow::new();
    term.set_title("Terminal app (leave empty to detect)");
    term.set_text(&state.prefs.terminal.borrow());
    // Saved as you type: an apply button lost the value when Settings closed first.
    let st = state.clone();
    term.connect_changed(move |r| persistence::save_terminal(&st.db, &st.prefs, r.text().trim()));
    term_group.add(&term);
    page.add(&term_group);
    page.add(&updates(state));
    page
}

fn updates(state: &Rc<AppState>) -> adw::PreferencesGroup {
    use crate::ui::update;
    let g = group("Updates", None);
    let version = adw::ActionRow::new();
    version.set_title(&format!("Luma {}", crate::core::update::CURRENT));
    version.set_subtitle("…");
    let check = gtk::Button::with_label("Check now");
    check.set_valign(gtk::Align::Center);
    let st = state.clone();
    check.connect_clicked(move |b| update::check_now(b, st.clone()));
    version.add_suffix(&check);
    g.add(&version);
    let auto = adw::SwitchRow::new();
    auto.set_title("Check for updates automatically");
    auto.set_subtitle("Once a day. Luma asks before it downloads anything.");
    auto.set_active(update::auto_enabled(state));
    let st = state.clone();
    auto.connect_active_notify(move |r| update::set_auto(&st, r.is_active()));
    auto.set_visible(crate::core::update::enabled_at_build());
    g.add(&auto);
    glib::spawn_future_local(async move {
        let kind = update::install_kind().await;
        version.set_subtitle(match &kind {
            crate::core::update::Install::Elsewhere(why) => why,
            k => update::describe(k),
        });
    });
    g
}

fn appearance(parent: &gtk::Window, state: &Rc<AppState>) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::new();
    page.set_title("Appearance");
    page.set_name(Some(Page::Appearance.name()));
    page.set_icon_name(Some(crate::application::icons::themed("luma-eye-symbolic")));

    let style = group("Style", None);
    let row = adw::ActionRow::new();
    row.set_title("Appearance");
    row.set_subtitle("Follow the system, or always light or dark");
    let seg = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    seg.add_css_class("fm-seg");
    seg.set_valign(gtk::Align::Center);
    let cur = match state.prefs.color_scheme.borrow().as_str() {
        "" => "default".to_string(),
        s => s.to_string(),
    };
    let mut first: Option<gtk::ToggleButton> = None;
    for (label, val) in [("System", "default"), ("Light", "light"), ("Dark", "dark")] {
        let b = gtk::ToggleButton::with_label(label);
        b.add_css_class("fm-seg-text");
        if let Some(f) = &first {
            b.set_group(Some(f));
        } else {
            first = Some(b.clone());
        }
        b.set_active(cur == val);
        let p = parent.clone();
        b.connect_toggled(move |b| {
            if b.is_active() {
                gtk::prelude::WidgetExt::activate_action(&p, "win.color-scheme", Some(&val.to_variant())).ok();
            }
        });
        seg.append(&b);
    }
    row.add_suffix(&seg);
    style.add(&row);
    page.add(&style);

    let icons = group("Icons", Some("File, folder and toolbar icons."));
    let mut packs: Vec<(String, String)> =
        vec![("System default".to_string(), String::new()), ("Luma".to_string(), "luma".to_string())];
    packs.extend(crate::application::icons::installed_packs().into_iter().map(|n| (n.clone(), n)));
    let pack = adw::ComboRow::new();
    pack.set_title("Icon pack");
    let labels: Vec<&str> = packs.iter().map(|(l, _)| l.as_str()).collect();
    pack.set_model(Some(&gtk::StringList::new(&labels)));
    let current = state.prefs.icon_pack.borrow().clone();
    pack.set_selected(packs.iter().position(|(_, v)| *v == current).unwrap_or(0) as u32);
    let p = parent.clone();
    pack.connect_selected_notify(move |r| {
        if let Some((_, v)) = packs.get(r.selected() as usize) {
            gtk::prelude::WidgetExt::activate_action(&p, "win.icon-pack", Some(&v.to_variant())).ok();
        }
    });
    icons.add(&pack);
    page.add(&icons);
    page
}

/// Open Settings on `page`.
pub fn show(parent: &gtk::Window, state: Rc<AppState>, page: Page) {
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title("Settings");
    dialog.add_css_class("fm-settings");
    dialog.set_search_enabled(true);
    // Room for all four tab titles beside the search button.
    dialog.set_content_width(720);
    dialog.add(&general(parent, &state));
    dialog.add(&appearance(parent, &state));
    let p = parent.clone();
    let (shortcuts, keys) =
        crate::ui::dialogs::shortcuts::page(state.clone(), Rc::new(move || apply_shortcuts_everywhere(&p)));
    dialog.add(&shortcuts);
    dialog.add_controller(keys);
    // Menus are built when they open, so they pick up new actions by themselves.
    dialog.add(&crate::ui::dialogs::extensions::page(parent, state, Rc::new(|| {})));
    dialog.set_visible_page_name(page.name());
    dialog.present(Some(parent));
}
