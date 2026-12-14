//! Updates: a quiet check in the background, and one dialog that walks
//! through what’s new, the download, the install and the restart.
//!
//! The check runs a few seconds after start and then hourly, but asks GitHub
//! at most once every 20 hours. A new version opens the dialog once per
//! session; “Skip this version” keeps it closed until the next one.

use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::application::state::AppState;
use crate::core::filesystem::human_size;
use crate::core::update::{Install, Release, current, notes_markup};
use crate::services::update::{self as svc, Check};
use crate::settings::persistence;

/// "0" turns the automatic check off.
pub const AUTO: &str = "update.auto";
/// The version the user chose to skip.
const SKIPPED: &str = "update.skipped";
/// Unix time of the last automatic check.
const CHECKED: &str = "update.checked";
const EVERY: Duration = Duration::from_secs(20 * 3600);

thread_local! {
    /// The open dialog, so a second check brings it forward instead of stacking.
    static OPEN: RefCell<Option<glib::WeakRef<adw::Dialog>>> = const { RefCell::new(None) };
    /// Versions already offered this session.
    static OFFERED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// How Luma was installed, worked out once.
    static INSTALL: RefCell<Option<Install>> = const { RefCell::new(None) };
}

pub fn auto_enabled(state: &AppState) -> bool {
    persistence::flag(&state.db, AUTO).as_deref() != Some("0")
}

pub fn set_auto(state: &AppState, on: bool) {
    persistence::set_flag(&state.db, AUTO, if on { "1" } else { "0" });
}

/// How Luma was installed (detected off the main thread, then cached).
pub async fn install_kind() -> Install {
    if let Some(i) = INSTALL.with(|c| c.borrow().clone()) {
        return i;
    }
    let i =
        gio::spawn_blocking(svc::detect).await.unwrap_or(Install::Elsewhere("Luma can’t tell how it was installed."));
    INSTALL.with(|c| *c.borrow_mut() = Some(i.clone()));
    i
}

/// "AppImage", "Debian package"… for Settings.
pub fn describe(i: &Install) -> &'static str {
    match i {
        Install::AppImage(_) => "AppImage",
        Install::Deb => "Debian package",
        Install::Rpm => "RPM package",
        Install::Pacman => "Arch package",
        Install::Portable { .. } => "Portable install",
        Install::Elsewhere(_) => "Updated outside Luma",
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Start the background check (primary instance only).
pub fn start(app: &adw::Application, state: Rc<AppState>) {
    if !crate::core::update::enabled_at_build() {
        return;
    }
    // Leftovers from an update that already went in.
    glib::spawn_future_local(async {
        let _ = gio::spawn_blocking(svc::clean_downloads).await;
    });
    let app = app.downgrade();
    glib::spawn_future_local(async move {
        glib::timeout_future(Duration::from_secs(8)).await;
        loop {
            let Some(a) = app.upgrade() else { return };
            background_check(&a, &state).await;
            drop(a);
            glib::timeout_future(Duration::from_secs(3600)).await;
        }
    });
}

async fn background_check(app: &adw::Application, state: &Rc<AppState>) {
    if !auto_enabled(state) || OPEN.with(|o| o.borrow().as_ref().and_then(|w| w.upgrade()).is_some()) {
        return;
    }
    let last: u64 = persistence::flag(&state.db, CHECKED).and_then(|v| v.parse().ok()).unwrap_or(0);
    if now().saturating_sub(last) < EVERY.as_secs() {
        return;
    }
    let result = gio::spawn_blocking(svc::check).await;
    let Ok(Ok(check)) = result else {
        // Offline or rate limited: say nothing, try again next hour.
        return;
    };
    persistence::set_flag(&state.db, CHECKED, &now().to_string());
    let Check::Available(rel) = check else { return };
    let v = rel.version().to_string();
    if persistence::flag(&state.db, SKIPPED).as_deref() == Some(v.as_str()) || OFFERED.with(|o| o.borrow().contains(&v))
    {
        return;
    }
    let Some(win) = app.active_window().or_else(|| app.windows().into_iter().next()) else { return };
    OFFERED.with(|o| o.borrow_mut().push(v));
    let ui = Ui::new(state.clone());
    ui.present(&win);
    let install = install_kind().await;
    ui.available(*rel, install);
    // Debug: press Update by itself, to watch the whole flow.
    #[cfg(debug_assertions)]
    if std::env::var("LUMA_UPDATE_AUTO").is_ok() {
        glib::timeout_future(Duration::from_secs(3)).await;
        ui.primary.emit_clicked();
    }
}

/// "Check for Updates…": open the dialog and check now.
pub fn check_now(parent: &impl IsA<gtk::Widget>, state: Rc<AppState>) {
    if let Some(d) = OPEN.with(|o| o.borrow().as_ref().and_then(|w| w.upgrade())) {
        d.present(Some(parent));
        return;
    }
    let ui = Ui::new(state);
    ui.present(parent);
    ui.check();
}

type Handler = Rc<dyn Fn(&Rc<Ui>)>;

fn h(f: impl Fn(&Rc<Ui>) + 'static) -> Handler {
    Rc::new(f)
}

struct Ui {
    state: Rc<AppState>,
    dialog: adw::Dialog,
    stack: gtk::Stack,
    // "status": one message, with a spinner while working.
    spinner: gtk::Spinner,
    status_title: gtk::Label,
    status_body: gtk::Label,
    // "available": the release.
    title: gtk::Label,
    meta: gtk::Label,
    notes: gtk::Label,
    why: gtk::Label,
    // "download"
    dl_title: gtk::Label,
    bar: gtk::ProgressBar,
    dl_detail: gtk::Label,
    // The bottom bar: a quiet action on the left, then secondary and primary.
    left: gtk::Button,
    second: gtk::Button,
    primary: gtk::Button,
    handlers: RefCell<[Option<Handler>; 3]>,
    cancel: RefCell<Option<Arc<AtomicBool>>>,
    /// The dialog may not close while an install runs.
    busy: Cell<bool>,
}

fn label(class: &str) -> gtk::Label {
    let l = gtk::Label::new(None);
    l.add_css_class(class);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l.set_xalign(0.0);
    l
}

fn app_icon(size: i32) -> gtk::Image {
    let i = gtk::Image::from_icon_name(crate::application::app::APP_ID);
    i.set_pixel_size(size);
    i.add_css_class("fm-update-icon");
    i
}

impl Ui {
    fn new(state: Rc<AppState>) -> Rc<Self> {
        let stack = gtk::Stack::new();
        stack.set_transition_type(gtk::StackTransitionType::Crossfade);
        stack.set_transition_duration(160);
        stack.set_vexpand(true);

        // ---- status ----
        let spinner = gtk::Spinner::new();
        spinner.set_size_request(24, 24);
        let status_title = label("fm-update-title");
        let status_body = label("fm-update-meta");
        for l in [&status_title, &status_body] {
            l.set_xalign(0.5);
            l.set_justify(gtk::Justification::Center);
            l.set_selectable(true);
        }
        let status = gtk::Box::new(gtk::Orientation::Vertical, 10);
        status.set_valign(gtk::Align::Center);
        status.set_margin_start(32);
        status.set_margin_end(32);
        status.set_margin_bottom(12);
        let icon = app_icon(72);
        icon.set_margin_bottom(6);
        status.append(&icon);
        status.append(&status_title);
        status.append(&status_body);
        status.append(&spinner);
        stack.add_named(&status, Some("status"));

        // ---- available ----
        let title = label("fm-update-title");
        let meta = label("fm-update-meta");
        let head_text = gtk::Box::new(gtk::Orientation::Vertical, 3);
        head_text.set_valign(gtk::Align::Center);
        head_text.append(&title);
        head_text.append(&meta);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        head.append(&app_icon(56));
        head.append(&head_text);
        let section = label("fm-update-section");
        section.set_text("What’s new");
        let notes = label("fm-update-notes-text");
        notes.set_selectable(true);
        notes.set_valign(gtk::Align::Start);
        let notes_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        notes_box.add_css_class("fm-update-notes");
        notes_box.append(&notes);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_vexpand(true);
        scroll.set_child(Some(&notes_box));
        scroll.add_css_class("fm-update-scroll");
        let why = label("fm-update-why");
        why.set_visible(false);
        let avail = gtk::Box::new(gtk::Orientation::Vertical, 12);
        avail.set_margin_start(24);
        avail.set_margin_end(24);
        avail.set_margin_bottom(16);
        avail.append(&head);
        avail.append(&section);
        avail.append(&scroll);
        avail.append(&why);
        stack.add_named(&avail, Some("available"));

        // ---- download ----
        let dl_title = label("fm-update-title");
        dl_title.set_xalign(0.5);
        dl_title.set_justify(gtk::Justification::Center);
        let bar = gtk::ProgressBar::new();
        bar.add_css_class("fm-update-progress");
        let dl_detail = label("fm-update-meta");
        dl_detail.set_xalign(0.5);
        let dl = gtk::Box::new(gtk::Orientation::Vertical, 12);
        dl.set_valign(gtk::Align::Center);
        dl.set_margin_start(40);
        dl.set_margin_end(40);
        dl.set_margin_bottom(12);
        let icon = app_icon(72);
        icon.set_margin_bottom(4);
        dl.append(&icon);
        dl.append(&dl_title);
        dl.append(&bar);
        dl.append(&dl_detail);
        stack.add_named(&dl, Some("download"));

        // ---- bottom bar ----
        let left = gtk::Button::new();
        left.add_css_class("flat");
        left.add_css_class("fm-update-skip");
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        let second = gtk::Button::new();
        let primary = gtk::Button::new();
        primary.add_css_class("suggested-action");
        let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        bottom.add_css_class("fm-update-bar");
        bottom.append(&left);
        bottom.append(&spacer);
        bottom.append(&second);
        bottom.append(&primary);

        let header = adw::HeaderBar::new();
        header.set_show_title(false);
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&header);
        tv.set_content(Some(&stack));
        tv.add_bottom_bar(&bottom);
        let dialog =
            adw::Dialog::builder().title("Software update").content_width(500).content_height(520).child(&tv).build();
        dialog.add_css_class("fm-update");

        let ui = Rc::new(Self {
            state,
            dialog,
            stack,
            spinner,
            status_title,
            status_body,
            title,
            meta,
            notes,
            why,
            dl_title,
            bar,
            dl_detail,
            left,
            second,
            primary,
            handlers: RefCell::default(),
            cancel: RefCell::default(),
            busy: Cell::new(false),
        });
        for (i, b) in [&ui.left, &ui.second, &ui.primary].into_iter().enumerate() {
            let w = Rc::downgrade(&ui);
            b.connect_clicked(move |_| {
                let Some(ui) = w.upgrade() else { return };
                let h = ui.handlers.borrow()[i].clone();
                if let Some(h) = h {
                    h(&ui);
                }
            });
        }
        // Closing mid-download cancels it; closing during the install waits.
        let w = Rc::downgrade(&ui);
        ui.dialog.connect_close_attempt(move |d| {
            if let Some(ui) = w.upgrade()
                && !ui.busy.get()
            {
                ui.stop_download();
                d.force_close();
            }
        });
        ui.dialog.set_can_close(false);
        // Keeps the Ui alive as long as the dialog is.
        let keep = RefCell::new(Some(ui.clone()));
        ui.dialog.connect_closed(move |_| {
            OPEN.with(|o| *o.borrow_mut() = None);
            keep.borrow_mut().take();
        });
        ui
    }

    fn present(&self, parent: &impl IsA<gtk::Widget>) {
        OPEN.with(|o| *o.borrow_mut() = Some(self.dialog.downgrade()));
        self.dialog.present(Some(parent));
    }

    fn close(&self) {
        self.dialog.force_close();
    }

    /// Set the three buttons: `(label, handler)`; `None` hides one.
    fn buttons(
        &self,
        left: Option<(&str, Handler)>,
        second: Option<(&str, Handler)>,
        primary: Option<(&str, Handler)>,
    ) {
        let mut hs = self.handlers.borrow_mut();
        for (i, (b, spec)) in
            [(&self.left, left), (&self.second, second), (&self.primary, primary)].into_iter().enumerate()
        {
            b.set_visible(spec.is_some());
            b.set_sensitive(true);
            hs[i] = spec.map(|(text, h)| {
                b.set_label(text);
                h
            });
        }
        drop(hs);
        if self.primary.is_visible() {
            self.primary.grab_focus();
        }
    }

    fn status(&self, title: &str, body: &str, working: bool) {
        self.status_title.set_text(title);
        self.status_title.remove_css_class("success");
        self.status_title.remove_css_class("error");
        self.status_body.set_text(body);
        self.status_body.set_visible(!body.is_empty());
        self.spinner.set_visible(working);
        self.spinner.set_spinning(working);
        self.stack.set_visible_child_name("status");
    }

    fn checking(self: &Rc<Self>) {
        self.status("Checking for updates…", "", true);
        self.buttons(None, Some(("Cancel", h(|ui: &Rc<Ui>| ui.close()))), None);
    }

    fn check(self: &Rc<Self>) {
        self.checking();
        let ui = self.clone();
        glib::spawn_future_local(async move {
            let result =
                gio::spawn_blocking(svc::check).await.unwrap_or_else(|_| Err("The check stopped unexpectedly.".into()));
            let install = install_kind().await;
            let db = &ui.state.db;
            match result {
                Ok(Check::Available(rel)) => {
                    persistence::set_flag(db, CHECKED, &now().to_string());
                    OFFERED.with(|o| o.borrow_mut().push(rel.version().to_string()));
                    ui.available(*rel, install);
                }
                Ok(Check::UpToDate) => {
                    persistence::set_flag(db, CHECKED, &now().to_string());
                    ui.up_to_date();
                }
                Err(e) => ui.failed("Can’t check for updates", &e, None, Some(h(|ui: &Rc<Ui>| ui.check()))),
            }
        });
    }

    fn up_to_date(self: &Rc<Self>) {
        self.status("Luma is up to date", &format!("Version {} is the newest release.", current()), false);
        self.buttons(None, None, Some(("Done", h(|ui: &Rc<Ui>| ui.close()))));
    }

    fn failed(self: &Rc<Self>, title: &str, detail: &str, page: Option<String>, retry: Option<Handler>) {
        self.busy.set(false);
        self.status(title, detail, false);
        self.status_title.add_css_class("error");
        let open: Option<(&str, Handler)> = page.map(|url| ("Open release page", h(move |_: &Rc<Ui>| open_uri(&url))));
        match retry {
            Some(r) => self.buttons(open, Some(("Close", h(|ui: &Rc<Ui>| ui.close()))), Some(("Try again", r))),
            None => self.buttons(open, None, Some(("Close", h(|ui: &Rc<Ui>| ui.close())))),
        }
    }

    fn available(self: &Rc<Self>, rel: Release, install: Install) {
        let version = rel.version().to_string();
        let arch = std::env::consts::ARCH;
        let asset = rel.asset_for(&install, arch).cloned();
        self.title.set_text(&format!("Luma {version} is available"));
        let mut meta = vec![format!("You have {}", current())];
        meta.extend(rel.published_day().map(|d| format!("Released {d}")));
        meta.extend(asset.as_ref().filter(|a| a.size > 0).map(|a| human_size(a.size as i64)));
        self.meta.set_text(&meta.join(" · "));
        let body = rel.body.as_deref().map(str::trim).unwrap_or_default();
        if body.is_empty() {
            self.notes.set_text("This release has no notes.");
        } else {
            self.notes.set_markup(&notes_markup(body));
        }
        // When Luma can't install it, say why and offer the release page instead.
        let why = match (&install, &asset) {
            (Install::Elsewhere(why), _) => Some((*why).to_string()),
            (_, None) => Some(format!("This release has no {} build for {arch}.", describe(&install))),
            _ => None,
        };
        self.why.set_text(why.as_deref().unwrap_or_default());
        self.why.set_visible(why.is_some());
        self.stack.set_visible_child_name("available");

        let skip = {
            let v = version.clone();
            h(move |ui: &Rc<Ui>| {
                persistence::set_flag(&ui.state.db, SKIPPED, &v);
                ui.close();
            })
        };
        let later: Handler = h(|ui: &Rc<Ui>| ui.close());
        let page = rel.html_url.clone();
        match asset {
            Some(asset) if why.is_none() => {
                let label = if install.needs_admin() { "Update…" } else { "Update" };
                let rel = Rc::new(rel);
                let go = h(move |ui: &Rc<Ui>| ui.download(rel.clone(), asset.clone(), install.clone()));
                self.buttons(Some(("Skip this version", skip)), Some(("Later", later)), Some((label, go)));
            }
            _ => {
                let open = h(move |ui: &Rc<Ui>| {
                    open_uri(&page);
                    ui.close();
                });
                self.buttons(
                    Some(("Skip this version", skip)),
                    Some(("Later", later)),
                    Some(("Open release page", open)),
                );
            }
        }
    }

    fn stop_download(&self) {
        if let Some(c) = self.cancel.borrow_mut().take() {
            c.store(true, Ordering::Relaxed);
        }
    }

    fn download(self: &Rc<Self>, rel: Rc<Release>, asset: crate::core::update::Asset, install: Install) {
        let version = rel.version().to_string();
        self.dl_title.set_text(&format!("Downloading Luma {version}"));
        self.bar.set_fraction(0.0);
        self.dl_detail.set_text("Starting…");
        self.stack.set_visible_child_name("download");
        let cancel = Arc::new(AtomicBool::new(false));
        *self.cancel.borrow_mut() = Some(cancel.clone());
        let (rel2, asset2, install2) = (rel.clone(), asset.clone(), install.clone());
        let back = h(move |ui: &Rc<Ui>| {
            ui.stop_download();
            ui.available((*rel2).clone(), install2.clone());
        });
        self.buttons(None, Some(("Cancel", back)), None);

        let (tx, rx) = async_channel::unbounded::<Result<(u64, u64), Result<PathBuf, String>>>();
        let thread_rel = (*rel).clone();
        std::thread::spawn(move || {
            let progress = |done, total| {
                let _ = tx.send_blocking(Ok((done, total)));
            };
            let result = svc::download(&thread_rel, &asset2, progress, &cancel);
            let _ = tx.send_blocking(Err(result));
        });
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let started = Instant::now();
            while let Ok(msg) = rx.recv().await {
                let Some(ui) = w.upgrade() else { return };
                match msg {
                    Ok((done, total)) => ui.progress(done, total, started.elapsed()),
                    Err(Ok(file)) => return ui.install(rel, file, install).await,
                    Err(Err(e)) if e.is_empty() => return, // cancelled; Cancel already went back
                    Err(Err(e)) => {
                        let (r, a, i) = (rel.clone(), asset.clone(), install.clone());
                        let retry = h(move |ui: &Rc<Ui>| ui.download(r.clone(), a.clone(), i.clone()));
                        return ui.failed("The update wasn’t downloaded", &e, Some(rel.html_url.clone()), Some(retry));
                    }
                }
            }
        });
    }

    fn progress(&self, done: u64, total: u64, elapsed: Duration) {
        let secs = elapsed.as_secs_f64();
        let rate = if secs > 0.5 { done as f64 / secs } else { 0.0 };
        let mut parts = Vec::new();
        if total > 0 {
            self.bar.set_fraction((done as f64 / total as f64).clamp(0.0, 1.0));
            parts.push(format!("{} of {}", human_size(done as i64), human_size(total as i64)));
        } else {
            self.bar.pulse();
            parts.push(human_size(done as i64));
        }
        if rate > 0.0 {
            parts.push(format!("{}/s", human_size(rate as i64)));
            if total > done {
                let left = ((total - done) as f64 / rate).ceil() as u64;
                parts.push(match left {
                    0..=59 => format!("{left} s left"),
                    _ => format!("about {} min left", left.div_ceil(60)),
                });
            }
        }
        self.dl_detail.set_text(&parts.join(" · "));
    }

    async fn install(self: &Rc<Self>, rel: Rc<Release>, file: PathBuf, install: Install) {
        self.cancel.borrow_mut().take();
        let version = rel.version().to_string();
        let body = if install.needs_admin() {
            "Enter your password if your system asks for it."
        } else {
            "This takes a few seconds."
        };
        self.status(&format!("Installing Luma {version}…"), body, true);
        self.buttons(None, None, None);
        self.busy.set(true);
        let (how, f, v) = (install.clone(), file.clone(), version.clone());
        let result = gio::spawn_blocking(move || svc::install(&how, &f, &v))
            .await
            .unwrap_or_else(|_| Err("The installer stopped unexpectedly.".into()));
        self.busy.set(false);
        match result {
            Ok(()) => {
                let _ = gio::spawn_blocking(svc::clean_downloads).await;
                persistence::set_flag(&self.state.db, SKIPPED, "");
                self.installed(&version, install);
            }
            // The password prompt was dismissed: back to the offer.
            Err(e) if e.is_empty() => self.available((*rel).clone(), install),
            Err(e) => {
                let page = rel.html_url.clone();
                let retry = h(move |ui: &Rc<Ui>| {
                    let (ui, r, f, i) = (ui.clone(), rel.clone(), file.clone(), install.clone());
                    glib::spawn_future_local(async move { ui.install(r, f, i).await });
                });
                self.failed("The update wasn’t installed", &e, Some(page), Some(retry));
            }
        }
    }

    fn installed(self: &Rc<Self>, version: &str, install: Install) {
        self.status(
            &format!("Luma {version} is installed"),
            "Restart Luma to start using it. Your tabs come back.",
            false,
        );
        self.status_title.add_css_class("success");
        let restart = h(move |ui: &Rc<Ui>| {
            svc::request_restart(&install);
            ui.close();
            if let Some(app) = gio::Application::default() {
                app.activate_action("quit", None);
            }
        });
        self.buttons(None, Some(("Later", h(|ui: &Rc<Ui>| ui.close()))), Some(("Restart now", restart)));
    }
}

fn open_uri(url: &str) {
    gtk::UriLauncher::new(url).launch(None::<&gtk::Window>, None::<&gio::Cancellable>, |r| {
        if let Err(e) = r {
            tracing::warn!("opening the release page: {e}");
        }
    });
}
