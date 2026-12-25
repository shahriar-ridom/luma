//! Luma's Open and Save window: what other apps show when they ask the
//! desktop portal for a file (see `application::portal`).
//!
//! The same sheet model as the main window, cut down to one job: places and
//! drives on the left, one folder on the sheet in any of the four views, and a
//! footer holding the file name (when saving), the type filter and the two
//! buttons. The search field looks through the folder and everything below it.
//! Nothing is overwritten without asking.

use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::application::{icons::themed, state::AppState};
use crate::core::filesystem::{LIST_ATTRS, WalkLimits, file_icon, human_size, is_dir, natural_cmp};
use crate::core::search::{self, KindFilter, SearchEvent, SearchQuery};
use crate::services::{
    mounts::{self, At},
    thumbnail::Thumbnailer,
};
use crate::ui::{
    breadcrumb::Breadcrumb,
    column_view::MillerColumns,
    dialogs,
    file_grid::{FileGrid, MAX_ICON, MIN_ICON},
    gallery_view::GalleryView,
    interact::ItemCtx,
    motion,
    path_entry::{Hooks, PathEntry},
    recent::tilde,
};

/// The main window's views: name, icon and label, in the order of Ctrl+1…4.
const VIEWS: [(&str, &str, &str); 4] = [
    ("grid", "luma-view-grid-symbolic", "Icons"),
    ("list", "luma-view-list-symbolic", "List"),
    ("column", "luma-view-columns-symbolic", "Columns"),
    ("gallery", "luma-view-gallery-symbolic", "Gallery"),
];

/// What the options menu sorts by, in the order of `Chooser::sort_cols`.
const SORT_KEYS: [&str; 3] = ["name", "size", "modified"];

/// A search stops here: past this, a longer name is quicker than scrolling.
const MAX_RESULTS: u32 = 1000;

#[derive(Clone, Debug, PartialEq)]
pub enum Mode {
    /// Pick files (or folders, with `directory`).
    Open { multiple: bool, directory: bool },
    /// Name one new file.
    Save { name: String },
    /// Pick the folder that `names` are saved into.
    SaveMany { names: Vec<String> },
}

/// A named group of patterns: rule 0 is a glob, 1 a MIME type.
#[derive(Clone, Debug, PartialEq)]
pub struct Filter {
    pub name: String,
    pub rules: Vec<(u32, String)>,
}

#[derive(Clone, Debug)]
pub struct Request {
    pub title: String,
    pub accept_label: Option<String>,
    pub mode: Mode,
    pub filters: Vec<Filter>,
    pub current_filter: Option<Filter>,
    pub folder: Option<PathBuf>,
}

#[derive(Debug)]
pub enum Answer {
    Picked { uris: Vec<String>, filter: Option<Filter> },
    Cancelled,
}

/// Where the sheet is: a folder, or the recent files list.
#[derive(Clone, PartialEq)]
enum Place {
    Folder(PathBuf),
    Recent,
}

/// What a row of the places panel does.
#[derive(Clone)]
enum Row {
    Go(Place),
    /// A drive that is not mounted yet: mount it, then go there.
    Mount(At),
}

struct Chooser {
    window: adw::Window,
    state: Rc<AppState>,
    req: Request,
    place: RefCell<Place>,
    back: RefCell<Vec<Place>>,
    forward: RefCell<Vec<Place>>,
    dir_list: gtk::DirectoryList,
    recent: gio::ListStore,
    filter_model: gtk::FilterListModel,
    filter: gtk::CustomFilter,
    selection: gtk::SelectionModel,
    view: gtk::ColumnView,
    where_col: gtk::ColumnViewColumn,
    grid: FileGrid,
    gallery: Rc<GalleryView>,
    columns: Rc<MillerColumns>,
    views: gtk::Stack,
    view_btns: Vec<gtk::ToggleButton>,
    /// The view the user chose; see `shown_view` for the one on screen.
    layout: RefCell<String>,
    /// Folder being shown, for the views' thumbnails and previews.
    dir: Rc<RefCell<PathBuf>>,
    /// Columns only: the folder of the last column used, and what is selected in it.
    column_at: RefCell<(PathBuf, Option<gio::FileInfo>)>,
    /// Files found by the search, shown in place of the folder.
    results: gio::ListStore,
    searching: Cell<bool>,
    /// Cancels the search under way; `None` when it is done.
    search_run: RefCell<Option<Arc<AtomicBool>>>,
    truncated: Cell<bool>,
    status: gtk::Label,
    volumes: gio::VolumeMonitor,
    crumbs: Breadcrumb,
    title: gtk::Label,
    places: gtk::ListBox,
    rows: RefCell<Vec<Row>>,
    location: Rc<PathEntry>,
    /// Icon size, for the icon view.
    zoom: gtk::Scale,
    /// Sorting and hidden files, for the options menu.
    options: gio::SimpleActionGroup,
    sort_cols: [gtk::ColumnViewColumn; 3],
    path_stack: gtk::Stack,
    search: gtk::SearchEntry,
    name: gtk::Entry,
    types: gtk::DropDown,
    accept: gtk::Button,
    nav: [gtk::Button; 3],
    show_hidden: Cell<bool>,
    empty: adw::StatusPage,
    list_stack: gtk::Stack,
    done: RefCell<Option<Box<dyn FnOnce(Answer)>>>,
}

fn file_of(info: &gio::FileInfo) -> Option<gio::File> {
    info.attribute_object("standard::file").and_downcast::<gio::File>()
}

fn path_of(info: &gio::FileInfo) -> Option<PathBuf> {
    file_of(info).and_then(|f| f.path())
}

/// The folder a search result is in, seen from where the search began.
fn found_in(root: &Path, file: &Path) -> String {
    let parent = file.parent().unwrap_or(root);
    match parent.strip_prefix(root) {
        Ok(rest) if !rest.as_os_str().is_empty() => rest.to_string_lossy().into_owned(),
        _ => tilde(parent),
    }
}

/// The line under the results.
fn results_text(found: u32, busy: bool, truncated: bool) -> String {
    match found {
        _ if truncated => format!("First {found} results · type more to narrow"),
        0 if busy => "Searching…".into(),
        0 => String::new(),
        n if busy => format!("{n} found so far…"),
        1 => "1 result".into(),
        n => format!("{n} results"),
    }
}

/// GTK's own filter type does the glob and MIME matching.
fn gtk_filter(f: &Filter) -> gtk::FileFilter {
    let g = gtk::FileFilter::new();
    g.set_name(Some(&f.name));
    for (kind, pat) in &f.rules {
        match kind {
            1 => g.add_mime_type(pat),
            _ => g.add_pattern(pat),
        }
    }
    g
}

/// "_Open" (a mnemonic) shown as "Open".
fn plain_label(s: &str) -> String {
    s.replace("__", "\u{0}").replace('_', "").replace('\u{0}', "_")
}

/// A folder name the user typed: one path component, not `.` or `..`.
pub fn valid_name(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() {
        return Err("Type a name.");
    }
    if name.contains('/') {
        return Err("A name can’t contain “/”.");
    }
    if name == "." || name == ".." {
        return Err("That name is reserved.");
    }
    Ok(())
}

fn modified(i: &gio::FileInfo) -> String {
    i.modification_date_time()
        .and_then(|d| d.to_local().ok())
        .and_then(|d| {
            let today = glib::DateTime::now_local().ok()?;
            let fmt = if d.ymd() == today.ymd() {
                "%H:%M"
            } else if d.year() == today.year() {
                "%e %b"
            } else {
                "%e %b %Y"
            };
            d.format(fmt).ok()
        })
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

fn sorter(f: impl Fn(&gio::FileInfo, &gio::FileInfo) -> std::cmp::Ordering + 'static) -> gtk::CustomSorter {
    gtk::CustomSorter::new(move |a, b| {
        let (Some(a), Some(b)) = (a.downcast_ref::<gio::FileInfo>(), b.downcast_ref::<gio::FileInfo>()) else {
            return gtk::Ordering::Equal;
        };
        f(a, b).then_with(|| natural_cmp(&a.display_name(), &b.display_name())).into()
    })
}

fn text_column(title: &str, width: i32, text: impl Fn(&gio::FileInfo) -> String + 'static) -> gtk::ColumnViewColumn {
    let f = gtk::SignalListItemFactory::new();
    f.connect_setup(|_, o| {
        let l = gtk::Label::new(None);
        l.set_xalign(0.0);
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        l.add_css_class("fm-chooser-meta");
        o.downcast_ref::<gtk::ListItem>().unwrap().set_child(Some(&l));
    });
    f.connect_bind(move |_, o| {
        let item = o.downcast_ref::<gtk::ListItem>().unwrap();
        if let (Some(info), Some(l)) =
            (item.item().and_downcast::<gio::FileInfo>(), item.child().and_downcast::<gtk::Label>())
        {
            l.set_text(&text(&info));
        }
    });
    let c = gtk::ColumnViewColumn::new(Some(title), Some(f));
    c.set_fixed_width(width);
    c
}

/// Show the chooser for `req`; `done` gets the answer exactly once.
pub fn open(
    app: &gtk::Application,
    state: Rc<AppState>,
    req: Request,
    done: impl FnOnce(Answer) + 'static,
) -> gtk::Window {
    let window = adw::Window::builder().application(app).default_width(960).default_height(660).build();
    window.add_css_class("fm-window");
    window.add_css_class("fm-chooser");
    window.set_title(Some(&req.title));
    window.set_width_request(480);
    window.set_height_request(320);

    // ---- header ----------------------------------------------------------
    let mk = |icon: &'static str, tip: &str| {
        let b = gtk::Button::from_icon_name(themed(icon));
        b.set_tooltip_text(Some(tip));
        b
    };
    let nav = [
        mk("luma-back-symbolic", "Back"),
        mk("luma-forward-symbolic", "Forward"),
        mk("luma-up-symbolic", "Parent folder"),
    ];
    let nav_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    nav_box.add_css_class("fm-seg");
    for b in &nav {
        nav_box.append(b);
    }
    let view_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    view_box.add_css_class("fm-seg");
    let mut view_btns: Vec<gtk::ToggleButton> = Vec::new();
    for (_, icon, tip) in VIEWS {
        let b = gtk::ToggleButton::new();
        b.set_icon_name(themed(icon));
        b.set_tooltip_text(Some(tip));
        b.set_group(view_btns.first());
        view_box.append(&b);
        view_btns.push(b);
    }
    let title = gtk::Label::new(Some(&req.title));
    title.add_css_class("fm-chooser-title");
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search"));
    search.set_tooltip_text(Some("Search this folder and the folders in it (Ctrl+F)"));
    search.set_width_chars(16);
    let new_folder = gtk::MenuButton::new();
    new_folder.set_icon_name(themed("luma-plus-symbolic"));
    new_folder.set_tooltip_text(Some("New folder"));
    let header = adw::HeaderBar::new();
    header.add_css_class("fm-header");
    header.set_title_widget(Some(&title));
    header.pack_start(&nav_box);
    header.pack_start(&view_box);
    header.pack_end(&search);
    let options_btn = gtk::MenuButton::new();
    options_btn.set_icon_name(themed("luma-options-symbolic"));
    options_btn.set_tooltip_text(Some("Sort and hidden files"));
    header.pack_end(&options_btn);
    header.pack_end(&new_folder);

    // ---- places ------------------------------------------------------------
    let places = gtk::ListBox::new();
    places.add_css_class("navigation-sidebar");
    places.set_selection_mode(gtk::SelectionMode::Single);
    places.set_header_func(|row, prev| {
        let t = row.widget_name();
        if prev.map(|p| p.widget_name()).as_ref() != Some(&t) && !t.is_empty() {
            let l = gtk::Label::new(Some(t.as_str()));
            l.add_css_class("fm-section");
            l.set_xalign(0.0);
            l.set_margin_top(12);
            l.set_margin_start(12);
            l.set_margin_bottom(4);
            row.set_header(Some(&l));
        } else {
            row.set_header(None::<&gtk::Widget>);
        }
    });
    let side = gtk::ScrolledWindow::new();
    side.set_child(Some(&places));
    side.set_hscrollbar_policy(gtk::PolicyType::Never);
    side.add_css_class("fm-sidebar");
    side.set_overflow(gtk::Overflow::Hidden);
    side.set_width_request(200);

    // ---- the folder ------------------------------------------------------------
    let dir_list = gtk::DirectoryList::new(Some(LIST_ATTRS), None::<&gio::File>);
    dir_list.set_monitored(true);
    let recent = gio::ListStore::new::<gio::FileInfo>();
    // The filter asks the chooser, which exists only further down.
    let me_cell: Rc<RefCell<std::rc::Weak<Chooser>>> = Rc::default();
    let cell = me_cell.clone();
    let filter = gtk::CustomFilter::new(move |o| {
        let (Some(c), Some(i)) = (cell.borrow().upgrade(), o.downcast_ref::<gio::FileInfo>()) else { return true };
        c.visible(i)
    });
    let filter_model = gtk::FilterListModel::new(Some(dir_list.clone()), Some(filter.clone()));
    let view = gtk::ColumnView::new(None::<gtk::SelectionModel>);
    view.add_css_class("fm-list");
    view.set_show_row_separators(false);

    let nf = gtk::SignalListItemFactory::new();
    nf.connect_setup(|_, o| {
        let b = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        b.append(&gtk::Image::new());
        let l = gtk::Label::new(None);
        l.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        l.set_xalign(0.0);
        b.append(&l);
        o.downcast_ref::<gtk::ListItem>().unwrap().set_child(Some(&b));
    });
    nf.connect_bind(|_, o| {
        let item = o.downcast_ref::<gtk::ListItem>().unwrap();
        let (Some(info), Some(b)) =
            (item.item().and_downcast::<gio::FileInfo>(), item.child().and_downcast::<gtk::Box>())
        else {
            return;
        };
        let img = b.first_child().and_downcast::<gtk::Image>().unwrap();
        if let Some(icon) = file_icon(&info) {
            img.set_from_gicon(&icon);
        }
        if let Some(l) = img.next_sibling().and_downcast::<gtk::Label>() {
            l.set_text(&info.display_name());
        }
    });
    let name_col = gtk::ColumnViewColumn::new(Some("Name"), Some(nf));
    name_col.set_expand(true);
    name_col.set_sorter(Some(&sorter(|a, b| natural_cmp(&a.display_name(), &b.display_name()))));
    let size_col = text_column("Size", 96, |i| if is_dir(i) { String::new() } else { human_size(i.size()) });
    size_col.set_sorter(Some(&sorter(|a, b| a.size().cmp(&b.size()))));
    let mod_col = text_column("Modified", 120, modified);
    mod_col.set_sorter(Some(&sorter(|a, b| a.modification_date_time().cmp(&b.modification_date_time()))));
    // Search results come from many folders.
    let cell = me_cell.clone();
    let where_col = text_column("Folder", 200, move |i| {
        let (Some(c), Some(p)) = (cell.borrow().upgrade(), path_of(i)) else { return String::new() };
        let root = c.dir.borrow().clone();
        found_in(&root, &p)
    });
    where_col.set_sorter(Some(&sorter(|a, b| path_of(a).cmp(&path_of(b)))));
    where_col.set_visible(false);
    for c in [&name_col, &where_col, &size_col, &mod_col] {
        view.append_column(c);
    }
    // Folders first whichever column sorts.
    let order = gtk::MultiSorter::new();
    order.append(gtk::CustomSorter::new(|a, b| {
        let d = |o: &glib::Object| o.downcast_ref::<gio::FileInfo>().is_some_and(is_dir);
        d(b).cmp(&d(a)).into()
    }));
    if let Some(s) = view.sorter() {
        order.append(s);
    }
    let sorted = gtk::SortListModel::new(Some(filter_model.clone()), Some(order));
    let multiple = matches!(req.mode, Mode::Open { multiple: true, .. });
    let selection: gtk::SelectionModel = if multiple {
        gtk::MultiSelection::new(Some(sorted)).upcast()
    } else {
        let s = gtk::SingleSelection::new(Some(sorted));
        s.set_autoselect(false);
        s.set_can_unselect(true);
        s.upcast()
    };
    view.set_model(Some(&selection));
    view.sort_by_column(Some(&name_col), gtk::SortType::Ascending);
    view.set_enable_rubberband(multiple);

    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&view));
    scroller.set_vexpand(true);

    // The other views show the same model and share its selection.
    let dir: Rc<RefCell<PathBuf>> = Rc::default();
    let ctx = ItemCtx::passive(dir.clone());
    let thumbs = Thumbnailer::default();
    let cell = me_cell.clone();
    let grid = FileGrid::new(&selection, &ctx, thumbs.clone(), move |info| {
        if let Some(c) = cell.borrow().upgrade() {
            c.activate(info);
        }
    });
    let gallery = GalleryView::new(&selection, &ctx, thumbs);
    let cell = me_cell.clone();
    let columns = MillerColumns::new(move |_| {
        if let Some(c) = cell.borrow().upgrade() {
            c.accept();
        }
    });
    let cell = me_cell.clone();
    columns.set_filter(move |i| cell.borrow().upgrade().is_none_or(|c| c.wanted_type(i)));
    let views = gtk::Stack::new();
    views.set_transition_type(gtk::StackTransitionType::Crossfade);
    views.set_transition_duration(160);
    // Only the visible view counts toward the minimum size (the gallery is tall).
    views.set_hhomogeneous(false);
    views.set_vhomogeneous(false);
    views.add_named(&grid.widget, Some("grid"));
    views.add_named(&scroller, Some("list"));
    views.add_named(&columns.widget, Some("column"));
    views.add_named(&gallery.widget, Some("gallery"));

    let empty = adw::StatusPage::new();
    empty.set_icon_name(Some(themed("luma-folder-symbolic")));
    empty.add_css_class("compact");
    let list_stack = gtk::Stack::new();
    list_stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    list_stack.set_transition_duration(160);
    list_stack.set_vhomogeneous(false);
    list_stack.set_hhomogeneous(false);
    list_stack.add_named(&views, Some("list"));
    list_stack.add_named(&empty, Some("empty"));

    // Path: breadcrumbs, or a typed location (Ctrl+L).
    let crumbs = Breadcrumb::new(|_| {});
    // Files are worth suggesting only where one can be picked.
    let location = PathEntry::new(!matches!(req.mode, Mode::Open { directory: true, .. } | Mode::SaveMany { .. }));
    let path_stack = gtk::Stack::new();
    path_stack.set_hhomogeneous(false);
    path_stack.set_hexpand(true);
    path_stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    path_stack.set_transition_duration(160);
    path_stack.add_named(&crumbs.widget, Some("crumbs"));
    path_stack.add_named(&location.entry, Some("entry"));
    let pathbar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    pathbar.add_css_class("pane-pathbar");
    pathbar.append(&path_stack);

    // ---- footer ------------------------------------------------------------------
    let name = gtk::Entry::new();
    name.set_hexpand(true);
    name.set_placeholder_text(Some("File name"));
    let name_label = gtk::Label::new(Some("Name"));
    name_label.add_css_class("fm-chooser-label");
    name_label.set_mnemonic_widget(Some(&name));
    let type_names: Vec<String> = req.filters.iter().map(|f| f.name.clone()).collect();
    let type_refs: Vec<&str> = type_names.iter().map(String::as_str).collect();
    let types = gtk::DropDown::from_strings(&type_refs);
    types.set_visible(req.filters.len() > 1);
    types.set_tooltip_text(Some("File type"));
    if let Some(i) = req.current_filter.as_ref().and_then(|c| req.filters.iter().position(|f| f == c)) {
        types.set_selected(i as u32);
    }
    let cancel = gtk::Button::with_label("Cancel");
    let accept_text = req.accept_label.as_deref().map(plain_label).unwrap_or_else(|| {
        match &req.mode {
            Mode::Open { directory: true, .. } => "Select",
            Mode::Open { .. } => "Open",
            Mode::Save { .. } => "Save",
            Mode::SaveMany { .. } => "Save Here",
        }
        .to_string()
    });
    let accept = gtk::Button::with_label(&accept_text);
    accept.add_css_class("suggested-action");
    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    footer.add_css_class("fm-chooser-bar");
    // How a search is going, or where the selected result is.
    let status = gtk::Label::new(None);
    status.add_css_class("fm-chooser-meta");
    status.set_xalign(0.0);
    status.set_hexpand(true);
    status.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    let saving = matches!(req.mode, Mode::Save { .. });
    if saving {
        footer.append(&name_label);
        footer.append(&name);
    } else {
        footer.append(&status);
    }
    let zoom = gtk::Scale::with_range(gtk::Orientation::Horizontal, MIN_ICON as f64, MAX_ICON as f64, 8.0);
    zoom.set_draw_value(false);
    zoom.set_width_request(120);
    zoom.set_tooltip_text(Some("Icon size"));
    zoom.set_visible(false);
    footer.append(&zoom);
    footer.append(&types);
    footer.append(&cancel);
    footer.append(&accept);
    // Only one folder-making button: in the header, where it adds to the sheet.
    new_folder.set_visible(!matches!(req.mode, Mode::Open { directory: false, .. }));

    let sheet = gtk::Box::new(gtk::Orientation::Vertical, 0);
    sheet.add_css_class("fm-sheet");
    sheet.add_css_class("fm-intro");
    sheet.set_overflow(gtk::Overflow::Hidden);
    sheet.set_hexpand(true);
    sheet.append(&pathbar);
    sheet.append(&list_stack);
    sheet.append(&footer);

    let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    body.add_css_class("fm-chooser-body");
    body.append(&side);
    body.append(&sheet);
    let tv = adw::ToolbarView::new();
    tv.set_top_bar_style(adw::ToolbarStyle::Flat);
    tv.add_top_bar(&header);
    tv.set_content(Some(&body));
    window.set_content(Some(&tv));

    // Narrow: the places panel steps aside, and the header keeps the views and the
    // search. The path bar and Alt+arrows still move between folders.
    let bp = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 760sp").expect("breakpoint"));
    bp.add_setter(&side, "visible", Some(&false.to_value()));
    bp.add_setter(&size_col, "visible", Some(&false.to_value()));
    bp.add_setter(&options_btn, "visible", Some(&false.to_value()));
    bp.add_setter(&title, "visible", Some(&false.to_value()));
    bp.add_setter(&nav_box, "visible", Some(&false.to_value()));
    bp.add_setter(&header, "decoration-layout", Some(&":close".to_value()));
    bp.add_setter(&search, "width-chars", Some(&8.to_value()));
    window.add_breakpoint(bp);
    // Without the panel, the sheet takes even margins.
    let b2 = body.clone();
    side.connect_visible_notify(move |s| {
        if s.is_visible() { b2.remove_css_class("fm-solo") } else { b2.add_css_class("fm-solo") }
    });

    let show_hidden = *state.prefs.show_hidden.borrow();
    // The view used here last, else the main window's default.
    let layout = state
        .db
        .window_state("chooser_view")
        .filter(|v| VIEWS.iter().any(|(n, _, _)| n == v))
        .unwrap_or_else(|| state.prefs.view());
    let this = Rc::new(Chooser {
        window: window.clone(),
        state,
        req,
        place: RefCell::new(Place::Folder(glib::home_dir())),
        back: RefCell::default(),
        forward: RefCell::default(),
        dir_list,
        recent,
        filter_model,
        filter,
        selection,
        view,
        where_col,
        grid,
        gallery,
        columns,
        views,
        view_btns,
        layout: RefCell::new(layout),
        dir,
        column_at: RefCell::default(),
        results: gio::ListStore::new::<gio::FileInfo>(),
        searching: Cell::new(false),
        search_run: RefCell::default(),
        truncated: Cell::new(false),
        status,
        volumes: gio::VolumeMonitor::get(),
        crumbs,
        title,
        places,
        rows: RefCell::default(),
        location,
        zoom,
        options: gio::SimpleActionGroup::new(),
        sort_cols: [name_col, size_col, mod_col],
        path_stack,
        search,
        name,
        types,
        accept,
        nav,
        show_hidden: Cell::new(show_hidden),
        empty,
        list_stack,
        done: RefCell::new(Some(Box::new(done))),
    });
    *me_cell.borrow_mut() = Rc::downgrade(&this);
    this.columns.set_show_hidden(show_hidden);
    if let Some(i) = VIEWS.iter().position(|(n, _, _)| *n == *this.layout.borrow()) {
        this.view_btns[i].set_active(true);
    }
    this.wire(&cancel, &new_folder);
    this.wire_options(&options_btn);
    motion::smooth_scroll(&this.window);
    this.fill_places();

    // Where to start: the app's suggestion, else the last folder used, else Home.
    let start = this.req.folder.clone().filter(|p| p.is_dir()).unwrap_or_else(|| {
        this.state
            .db
            .window_state("chooser_folder")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(glib::home_dir)
    });
    this.go(Place::Folder(start), true);
    if let Mode::Save { name } = &this.req.mode {
        this.name.set_text(name);
        // Select the name without its extension, ready to type over.
        let stem = Path::new(name).file_stem().map(|s| s.to_string_lossy().chars().count()).unwrap_or(0);
        this.name.grab_focus();
        this.name.select_region(0, stem as i32);
    } else {
        this.search.set_key_capture_widget(Some(&this.window));
        this.focus_view();
    }
    this.update();
    // Handlers only hold weak references: the window keeps the chooser alive.
    let keep = RefCell::new(Some(this.clone()));
    window.connect_destroy(move |_| {
        if let Some(c) = keep.borrow_mut().take() {
            c.stop_search();
            c.columns.clear();
        }
    });
    // Enter anywhere that does not take it itself means Open (or Save).
    window.set_default_widget(Some(&this.accept));
    window.present();
    // Development aids: `FM_CHOOSER_VIEW=grid` picks a view, `FM_CHOOSER_SEARCH=text`
    // searches, and `FM_CHOOSER_ACCEPT=1` presses the primary button.
    #[cfg(debug_assertions)]
    if let Some(i) = std::env::var("FM_CHOOSER_VIEW").ok().and_then(|v| VIEWS.iter().position(|(n, _, _)| *n == v)) {
        this.view_btns[i].set_active(true);
    }
    #[cfg(debug_assertions)]
    if let Ok(q) = std::env::var("FM_CHOOSER_SEARCH") {
        this.search.set_text(&q);
    }
    #[cfg(debug_assertions)]
    if std::env::var("FM_CHOOSER_ACCEPT").is_ok() {
        let c = this.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || c.accept());
    }
    window.upcast()
}

impl Chooser {
    fn wire(self: &Rc<Self>, cancel: &gtk::Button, new_folder: &gtk::MenuButton) {
        let w = Rc::downgrade(self);
        let me = move || w.upgrade();

        let m = me.clone();
        self.search.connect_search_changed(move |_| {
            if let Some(c) = m() {
                c.on_search();
            }
        });
        // Enter in the search field moves on to the results.
        let m = me.clone();
        self.search.connect_activate(move |_| {
            if let Some(c) = m() {
                c.focus_view();
            }
        });
        let m = me.clone();
        self.types.connect_selected_notify(move |_| {
            if let Some(c) = m() {
                c.refilter();
                c.retype_name();
            }
        });
        for (b, (name, _, _)) in self.view_btns.iter().zip(VIEWS) {
            let m = me.clone();
            b.connect_toggled(move |b| {
                if let (true, Some(c)) = (b.is_active(), m()) {
                    c.set_view(name);
                }
            });
        }
        let m = me.clone();
        self.gallery.connect_activate(move |pos| {
            if let Some(c) = m()
                && let Some(info) = c.selection.item(pos).and_downcast::<gio::FileInfo>()
            {
                c.activate(&info);
            }
        });
        let m = me.clone();
        self.columns.set_on_select(move |dir, info| {
            let Some(c) = m() else { return };
            if let Some(i) = &info {
                i.set_attribute_object("standard::file", &gio::File::for_path(dir.join(i.name())));
            }
            *c.column_at.borrow_mut() = (dir.to_path_buf(), info);
            c.on_selection();
        });

        // Drives that come and go.
        let changed = || {
            let me = me.clone();
            move || {
                // Once the monitor has settled: a mount and its volume change together.
                let me = me.clone();
                glib::idle_add_local_once(move || {
                    if let Some(c) = me() {
                        c.fill_places();
                        c.mark_place();
                    }
                });
            }
        };
        let vm = &self.volumes;
        let (a, b, c, d) = (changed(), changed(), changed(), changed());
        let ids = [
            vm.connect_mount_added(move |_, _| a()),
            vm.connect_mount_removed(move |_, _| b()),
            vm.connect_volume_added(move |_, _| c()),
            vm.connect_volume_removed(move |_, _| d()),
        ];
        // The monitor outlives this window.
        let (vm, ids) = (vm.clone(), RefCell::new(Some(ids)));
        self.window.connect_destroy(move |_| {
            for id in ids.take().into_iter().flatten() {
                vm.disconnect(id);
            }
        });

        let m = me.clone();
        self.filter_model.connect_items_changed(move |_, _, _, _| {
            if let Some(c) = m() {
                c.update_empty();
                c.update();
                c.focus_first_row();
            }
        });
        let m = me.clone();
        self.dir_list.connect_loading_notify(move |_| {
            if let Some(c) = m() {
                c.update_empty();
                c.fill_gallery();
            }
        });

        let m = me.clone();
        self.selection.connect_selection_changed(move |_, _, _| {
            if let Some(c) = m() {
                c.on_selection();
            }
        });
        let m = me.clone();
        self.view.connect_activate(move |v, pos| {
            let (Some(c), Some(info)) = (m(), v.model().and_then(|s| s.item(pos)).and_downcast::<gio::FileInfo>())
            else {
                return;
            };
            // Enter on a row that only has keyboard focus picks that row.
            if !c.selection.is_selected(pos) {
                c.selection.select_item(pos, true);
            }
            c.activate(&info);
        });

        let m = me.clone();
        self.nav[0].connect_clicked(move |_| {
            if let Some(c) = m() {
                c.step(true);
            }
        });
        let m = me.clone();
        self.nav[1].connect_clicked(move |_| {
            if let Some(c) = m() {
                c.step(false);
            }
        });
        let m = me.clone();
        self.nav[2].connect_clicked(move |_| {
            if let Some(c) = m() {
                c.up();
            }
        });
        let m = me.clone();
        self.places.connect_row_activated(move |_, row| {
            let Some(c) = m() else { return };
            let r = c.rows.borrow().get(row.index() as usize).cloned();
            match r {
                Some(Row::Go(p)) => c.go(p, true),
                Some(Row::Mount(at)) => c.mount(at),
                None => {}
            }
        });

        // The crumbs were built before the chooser existed: point them here.
        let m = me.clone();
        self.crumbs.set_on_nav(move |p| {
            if let Some(c) = m() {
                c.go(Place::Folder(p), true);
            }
        });

        let m = me.clone();
        self.crumbs.set_on_edit(move || {
            if let Some(c) = m() {
                c.edit_location();
            }
        });
        let (m, m2, m3) = (me.clone(), me.clone(), me.clone());
        self.location.set_hooks(Hooks {
            cwd: Box::new(move || m().and_then(|c| c.folder())),
            go: Box::new(move |p| {
                if let Some(c) = m2() {
                    c.go_typed(p);
                }
            }),
            leave: Box::new(move |refocus| {
                if let Some(c) = m3() {
                    c.leave_location(refocus);
                }
            }),
        });

        let m = me.clone();
        self.name.connect_changed(move |e| {
            e.remove_css_class("error");
            if let Some(c) = m() {
                c.update();
            }
        });
        let m = me.clone();
        self.name.connect_activate(move |_| {
            if let Some(c) = m() {
                c.accept();
            }
        });

        let m = me.clone();
        self.accept.connect_clicked(move |_| {
            if let Some(c) = m() {
                c.accept();
            }
        });
        let m = me.clone();
        cancel.connect_clicked(move |_| {
            if let Some(c) = m() {
                c.finish(Answer::Cancelled);
            }
        });
        let m = me.clone();
        self.window.connect_close_request(move |_| {
            if let Some(c) = m() {
                c.finish(Answer::Cancelled);
            }
            glib::Propagation::Proceed
        });

        // New folder: a name in a small popover.
        let entry = gtk::Entry::new();
        entry.set_placeholder_text(Some("Folder name"));
        let create = gtk::Button::with_label("Create");
        create.add_css_class("suggested-action");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.append(&entry);
        row.append(&create);
        let note = gtk::Label::new(None);
        note.add_css_class("fm-chooser-meta");
        note.set_xalign(0.0);
        note.set_visible(false);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
        col.set_margin_top(10);
        col.set_margin_bottom(10);
        col.set_margin_start(10);
        col.set_margin_end(10);
        let heading = gtk::Label::new(Some("New folder"));
        heading.add_css_class("fm-section");
        heading.set_xalign(0.0);
        col.append(&heading);
        col.append(&row);
        col.append(&note);
        let pop = gtk::Popover::new();
        pop.set_child(Some(&col));
        motion::pop_in(&pop);
        new_folder.set_popover(Some(&pop));
        let e2 = entry.clone();
        pop.connect_show(move |_| {
            e2.set_text("");
            e2.grab_focus();
        });
        let make = {
            let (m, entry, note, pop) = (me.clone(), entry.clone(), note.clone(), pop.clone());
            Rc::new(move || {
                let Some(c) = m() else { return };
                let Some(dir) = c.folder() else { return };
                let n = entry.text().to_string();
                if let Err(e) = valid_name(&n) {
                    note.set_text(e);
                    note.set_visible(true);
                    return;
                }
                let target = dir.join(n.trim());
                let (c, note, pop) = (c.clone(), note.clone(), pop.clone());
                glib::spawn_future_local(async move {
                    match gio::File::for_path(&target).make_directory_future(glib::Priority::DEFAULT).await {
                        Ok(()) => {
                            pop.popdown();
                            c.go(Place::Folder(target), true);
                        }
                        Err(e) => {
                            note.set_text(&if e.matches(gio::IOErrorEnum::Exists) {
                                "Something with that name is already here.".to_string()
                            } else {
                                e.message().to_string()
                            });
                            note.set_visible(true);
                        }
                    }
                });
            })
        };
        let mk = make.clone();
        entry.connect_activate(move |_| mk());
        create.connect_clicked(move |_| make());

        // Keys: Esc leaves the search, then cancels; Ctrl+F searches, Ctrl+L types a
        // location, Ctrl+H shows hidden files, Ctrl+1…4 change the view, Alt+arrows
        // move through history.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let m = me.clone();
        keys.connect_key_pressed(move |_, key, _, mods| {
            use gtk::gdk::{Key, ModifierType as M};
            let Some(c) = m() else { return glib::Propagation::Proceed };
            let ctrl = mods.contains(M::CONTROL_MASK);
            let alt = mods.contains(M::ALT_MASK);
            match key {
                Key::Escape if c.path_stack.visible_child_name().as_deref() == Some("entry") => c.leave_location(true),
                Key::Escape if !c.search.text().is_empty() => {
                    c.search.set_text("");
                    c.focus_view();
                }
                Key::Escape => c.finish(Answer::Cancelled),
                Key::f | Key::F if ctrl => {
                    c.search.grab_focus();
                }
                Key::Down if c.search_has_focus() => c.focus_view(),
                Key::_1 if ctrl => c.view_btns[0].set_active(true),
                Key::_2 if ctrl => c.view_btns[1].set_active(true),
                Key::_3 if ctrl => c.view_btns[2].set_active(true),
                Key::_4 if ctrl => c.view_btns[3].set_active(true),
                Key::l | Key::L if ctrl => c.edit_location(),
                Key::h | Key::H if ctrl => c.options.activate_action("hidden", None),
                Key::Left if alt => c.step(true),
                Key::Right if alt => c.step(false),
                Key::Up if alt => c.up(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.window.add_controller(keys);
    }

    fn visible(&self, i: &gio::FileInfo) -> bool {
        if !self.show_hidden.get() && (i.is_hidden() || i.is_backup()) {
            return false;
        }
        // Recent is only filtered; search results already match.
        let q = self.search.text().trim().to_lowercase();
        if !self.searching.get() && !q.is_empty() && !i.display_name().to_lowercase().contains(&q) {
            return false;
        }
        self.wanted_type(i)
    }

    /// Whether this kind of file is one the app asked for.
    fn wanted_type(&self, i: &gio::FileInfo) -> bool {
        if is_dir(i) {
            return true;
        }
        // Picking folders: files only add noise.
        if matches!(self.req.mode, Mode::Open { directory: true, .. } | Mode::SaveMany { .. }) {
            return false;
        }
        match self.current_filter() {
            Some(f) => gtk_filter(&f).match_(i),
            None => true,
        }
    }

    /// The type or the hidden files setting changed.
    fn refilter(self: &Rc<Self>) {
        self.filter.changed(gtk::FilterChange::Different);
        if self.searching.get() {
            // The search left out what was not wanted then.
            self.on_search();
        } else if self.shown_view() == "column" {
            self.show_columns();
        }
    }

    // ---- views -------------------------------------------------------------

    /// The view on screen. Columns follow one folder downward, so results and
    /// recent files, which come from many, are listed instead.
    fn shown_view(&self) -> String {
        let v = self.layout.borrow().clone();
        let scattered = self.searching.get() || *self.place.borrow() == Place::Recent;
        if v == "column" && scattered { "list".into() } else { v }
    }

    fn set_view(self: &Rc<Self>, name: &str) {
        // Leaving the columns: stay in the folder they led to.
        let deep = (self.shown_view() == "column" && name != "column").then(|| self.folder()).flatten();
        *self.layout.borrow_mut() = name.to_string();
        let _ = self.state.db.set_window_state("chooser_view", name);
        match deep {
            Some(d) if Place::Folder(d.clone()) != *self.place.borrow() => self.go(Place::Folder(d), true),
            _ => {
                self.selection.unselect_all();
                self.sync_view();
            }
        }
        self.focus_view();
    }

    /// Bring the view on screen in line with the layout, the place and the search.
    fn sync_view(self: &Rc<Self>) {
        let v = self.shown_view();
        if v == "column" {
            self.show_columns();
        }
        self.where_col.set_visible(self.searching.get());
        self.views.set_visible_child_name(&v);
        self.zoom.set_visible(v == "grid");
        self.fill_gallery();
        self.update();
        self.update_empty();
    }

    fn show_columns(&self) {
        let dir = self.dir.borrow().clone();
        *self.column_at.borrow_mut() = (dir.clone(), None);
        self.columns.set_root(dir);
        self.update();
    }

    /// The gallery shows its first file at once. Not when saving or picking a
    /// folder: there a selection changes the file name or the folder.
    fn fill_gallery(&self) {
        let opening = matches!(self.req.mode, Mode::Open { directory: false, .. });
        let loading = !self.searching.get() && self.dir_list.is_loading();
        if opening
            && !loading
            && self.shown_view() == "gallery"
            && self.selection.n_items() > 0
            && self.selection.selection().is_empty()
        {
            self.selection.select_item(0, true);
            if !self.search_has_focus() {
                self.gallery.focus(0);
            }
        }
    }

    /// Keyboard focus to the files.
    fn focus_view(&self) {
        let any = self.selection.n_items() > 0;
        match self.shown_view().as_str() {
            "column" => self.columns.focus(),
            "grid" if any => self.grid.focus(0),
            "gallery" if any => self.gallery.focus(0),
            "list" if any => {
                self.view.grab_focus();
                self.view.scroll_to(0, None, gtk::ListScrollFlags::FOCUS, None);
            }
            "grid" => {
                self.grid.widget.child_focus(gtk::DirectionType::TabForward);
            }
            _ => {
                self.view.grab_focus();
            }
        }
    }

    // ---- search ------------------------------------------------------------

    fn search_has_focus(&self) -> bool {
        gtk::prelude::GtkWindowExt::focus(&self.window).is_some_and(|f| f.is_ancestor(&self.search))
    }

    fn stop_search(&self) {
        if let Some(c) = self.search_run.take() {
            c.store(true, Ordering::Relaxed);
        }
    }

    /// The search text changed: look through the folder and those below it, or
    /// go back to the folder when the field is empty.
    fn on_search(self: &Rc<Self>) {
        self.stop_search();
        self.truncated.set(false);
        let q = self.search.text().trim().to_string();
        let place = self.place.borrow().clone();
        match place {
            Place::Folder(root) if !q.is_empty() => {
                self.results.remove_all();
                self.selection.unselect_all();
                self.searching.set(true);
                self.filter_model.set_model(Some(&self.results));
                self.start_search(root, q);
            }
            Place::Folder(_) => {
                // Going to another folder already left the search.
                if !self.searching.replace(false) {
                    return;
                }
                self.selection.unselect_all();
                self.filter_model.set_model(Some(&self.dir_list));
                self.results.remove_all();
            }
            Place::Recent => self.filter.changed(gtk::FilterChange::Different),
        }
        self.sync_view();
    }

    fn start_search(self: &Rc<Self>, root: PathBuf, name: String) {
        let folders = matches!(self.req.mode, Mode::Open { directory: true, .. } | Mode::SaveMany { .. });
        let (cancel, rx) = search::spawn(SearchQuery {
            root,
            name,
            kind: if folders { KindFilter::Folders } else { KindFilter::Any },
            recursive: true,
            hidden: self.show_hidden.get(),
            // As in the main window's search, remote folders are left out.
            limits: WalkLimits { skip: crate::integrations::network::remote_trees(), same_fs: false },
            ..Default::default()
        });
        *self.search_run.borrow_mut() = Some(cancel.clone());
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(ev) = rx.recv().await {
                let mut batch: Vec<gio::FileInfo> = Vec::new();
                let mut done = false;
                match ev {
                    SearchEvent::Hits(hits) => {
                        for h in hits {
                            if cancel.load(Ordering::Relaxed) {
                                return;
                            }
                            let f = gio::File::for_path(&h.path);
                            let q =
                                f.query_info_future(LIST_ATTRS, gio::FileQueryInfoFlags::NONE, glib::Priority::DEFAULT);
                            if let Ok(info) = q.await {
                                info.set_attribute_object("standard::file", &f);
                                batch.push(info);
                            }
                        }
                    }
                    SearchEvent::Done { truncated, .. } => {
                        done = true;
                        if let Some(c) = me.upgrade().filter(|_| !cancel.load(Ordering::Relaxed)) {
                            c.truncated.set(truncated);
                        }
                    }
                }
                // A newer search, or none, may have taken over meanwhile.
                let Some(c) = me.upgrade().filter(|_| !cancel.load(Ordering::Relaxed)) else { return };
                batch.retain(|i| c.wanted_type(i));
                let room = MAX_RESULTS.saturating_sub(c.results.n_items()) as usize;
                if batch.len() > room {
                    batch.truncate(room);
                    c.truncated.set(true);
                    cancel.store(true, Ordering::Relaxed);
                    done = true;
                }
                if done {
                    c.search_run.take();
                }
                c.results.extend_from_slice(&batch);
                c.fill_gallery();
                c.update();
                c.update_empty();
                if done {
                    return;
                }
            }
        });
    }

    // ---- places ------------------------------------------------------------

    fn current_filter(&self) -> Option<Filter> {
        if self.req.filters.is_empty() {
            return self.req.current_filter.clone();
        }
        self.req.filters.get(self.types.selected() as usize).cloned()
    }

    /// Saving with a type picked: give the name that type's extension.
    fn retype_name(&self) {
        let Mode::Save { .. } = self.req.mode else { return };
        let Some(f) = self.current_filter() else { return };
        let Some(ext) = f.rules.iter().find_map(|(k, p)| {
            (*k == 0).then(|| p.strip_prefix("*.")).flatten().filter(|e| !e.contains(['*', '?', '[']))
        }) else {
            return;
        };
        let name = self.name.text().to_string();
        let stem = Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if !stem.is_empty() {
            self.name.set_text(&format!("{stem}.{ext}"));
        }
    }

    /// Turn the breadcrumbs into an entry with the path in it.
    fn edit_location(&self) {
        self.path_stack.set_visible_child_name("entry");
        self.location.begin(self.folder().as_deref());
    }

    /// Back to the breadcrumbs; with `refocus`, the keyboard goes to the files.
    fn leave_location(&self, refocus: bool) {
        self.location.close();
        self.path_stack.set_visible_child_name("crumbs");
        if refocus {
            self.focus_view();
        }
    }

    /// Go to a path that was typed or pasted.
    fn go_typed(self: &Rc<Self>, p: PathBuf) {
        if p.is_dir() {
            self.go(Place::Folder(p), true);
            self.leave_location(true);
            return;
        }
        let Some(dir) = p.parent().map(Path::to_path_buf).filter(|_| p.is_file()) else {
            return self.location.reject();
        };
        // A file: pick it (or, saving, use its name there).
        match self.req.mode {
            Mode::Open { directory: false, .. } => {
                let _ = self.state.db.record_file(&p);
                let uris = vec![gio::File::for_path(&p).uri().to_string()];
                self.finish(Answer::Picked { uris, filter: self.current_filter() });
            }
            Mode::Save { .. } => {
                self.go(Place::Folder(dir), true);
                self.leave_location(false);
                if let Some(n) = p.file_name() {
                    self.name.set_text(&n.to_string_lossy());
                }
                self.accept();
            }
            _ => self.location.reject(),
        }
    }

    // ---- options -------------------------------------------------------------

    /// The options menu (sorting, hidden files) and the icon size. Sorting is
    /// the list's own, so its headers and this menu always agree, and the
    /// other views follow. All of it is remembered.
    fn wire_options(self: &Rc<Self>, button: &gtk::MenuButton) {
        let saved = self.state.db.window_state("chooser_sort").unwrap_or_default();
        let (key, order) = saved.split_once(' ').unwrap_or(("name", "ascending"));
        let key = if SORT_KEYS.contains(&key) { key } else { "name" };
        let order = if order == "descending" { order } else { "ascending" };
        let radio = |name: &str, now: &str| {
            let a = gio::SimpleAction::new_stateful(name, Some(glib::VariantTy::STRING), &now.to_variant());
            self.options.add_action(&a);
            a
        };
        let (sort, dir) = (radio("sort", key), radio("order", order));
        for a in [&sort, &dir] {
            let w = Rc::downgrade(self);
            a.connect_activate(move |a, v| {
                if let (Some(c), Some(v)) = (w.upgrade(), v) {
                    a.set_state(v);
                    c.apply_sort();
                }
            });
        }
        let hidden = gio::SimpleAction::new_stateful("hidden", None, &self.show_hidden.get().to_variant());
        let w = Rc::downgrade(self);
        hidden.connect_activate(move |a, _| {
            let Some(c) = w.upgrade() else { return };
            let on = !c.show_hidden.get();
            a.set_state(&on.to_variant());
            c.show_hidden.set(on);
            c.columns.set_show_hidden(on);
            c.refilter();
        });
        self.options.add_action(&hidden);
        self.window.insert_action_group("chooser", Some(&self.options));
        self.apply_sort();
        // A click on a list header.
        if let Some(s) = self.view.sorter().and_downcast::<gtk::ColumnViewSorter>() {
            let w = Rc::downgrade(self);
            s.connect_changed(move |s, _| {
                let Some(c) = w.upgrade() else { return };
                let Some(i) = c.sort_cols.iter().position(|col| Some(col) == s.primary_sort_column().as_ref()) else {
                    return;
                };
                let order =
                    if s.primary_sort_order() == gtk::SortType::Descending { "descending" } else { "ascending" };
                sort.set_state(&SORT_KEYS[i].to_variant());
                dir.set_state(&order.to_variant());
                let _ = c.state.db.set_window_state("chooser_sort", &format!("{} {order}", SORT_KEYS[i]));
            });
        }

        let menu = gio::Menu::new();
        let section = |title: Option<&str>, items: &[(&str, &str)]| {
            let m = gio::Menu::new();
            for (label, action) in items {
                m.append(Some(label), Some(action));
            }
            menu.append_section(title, &m);
        };
        section(
            Some("Sort by"),
            &[("Name", "chooser.sort::name"), ("Size", "chooser.sort::size"), ("Modified", "chooser.sort::modified")],
        );
        section(None, &[("Ascending", "chooser.order::ascending"), ("Descending", "chooser.order::descending")]);
        section(None, &[("Show hidden files", "chooser.hidden")]);
        button.set_menu_model(Some(&menu));
        if let Some(p) = button.popover() {
            p.set_has_arrow(false);
            motion::pop_in(&p);
        }

        let size = self.state.db.window_state("chooser_zoom").and_then(|v| v.parse::<i32>().ok());
        if let Some(px) = size {
            self.grid.set_icon_size(px);
        }
        self.zoom.set_value(self.grid.icon_size() as f64);
        let w = Rc::downgrade(self);
        self.zoom.connect_value_changed(move |z| {
            if let Some(c) = w.upgrade() {
                c.grid.set_icon_size(z.value() as i32);
                let _ = c.state.db.set_window_state("chooser_zoom", &c.grid.icon_size().to_string());
            }
        });
    }

    fn apply_sort(&self) {
        let state = |n: &str| self.options.action_state(n).and_then(|v| v.str().map(str::to_string));
        let i = state("sort").and_then(|k| SORT_KEYS.iter().position(|s| *s == k)).unwrap_or(0);
        let order = match state("order").as_deref() {
            Some("descending") => gtk::SortType::Descending,
            _ => gtk::SortType::Ascending,
        };
        // Clear it first: an earlier column would stay on as a second key, arrow and all.
        self.view.sort_by_column(None, order);
        self.view.sort_by_column(Some(&self.sort_cols[i]), order);
    }

    fn fill_places(self: &Rc<Self>) {
        use glib::UserDirectory as U;
        self.places.remove_all();
        let folder = |p: PathBuf| Row::Go(Place::Folder(p));
        let mut rows: Vec<(&str, &'static str, String, Row)> = Vec::new();
        rows.push(("", "luma-history-symbolic", "Recent".into(), Row::Go(Place::Recent)));
        rows.push(("", "luma-home-symbolic", "Home".into(), folder(glib::home_dir())));
        for (d, icon, label) in [
            (U::Desktop, "luma-desktop-symbolic", "Desktop"),
            (U::Documents, "luma-documents-symbolic", "Documents"),
            (U::Downloads, "luma-downloads-symbolic", "Downloads"),
            (U::Pictures, "luma-pictures-symbolic", "Pictures"),
            (U::Music, "luma-music-symbolic", "Music"),
            (U::Videos, "luma-videos-symbolic", "Videos"),
        ] {
            if let Some(p) = glib::user_special_dir(d).filter(|p| *p != glib::home_dir()) {
                rows.push(("", icon, label.into(), folder(p)));
            }
        }
        for b in self.state.db.bookmarks().unwrap_or_default() {
            if crate::ui::sidebar::builtin_favorite(&b.path) {
                continue;
            }
            rows.push(("Favorites", "luma-folder-symbolic", b.name.clone(), folder(b.path.clone())));
        }
        rows.push(("Devices", "luma-drive-symbolic", "Computer".into(), folder(PathBuf::from("/"))));
        for d in mounts::devices(&self.volumes) {
            let row = match d.at {
                At::Folder(p) => folder(p),
                at => Row::Mount(at),
            };
            rows.push(("Devices", d.icon, d.name, row));
        }
        for m in self.volumes.mounts().into_iter().filter(|m| !m.is_shadowed()) {
            let root = m.root();
            if let Some(p) = root.path().filter(|_| !root.has_uri_scheme("file")) {
                rows.push(("Network", "luma-network-symbolic", m.name().to_string(), folder(p)));
            }
        }
        let mut kept = Vec::with_capacity(rows.len());
        for (section, icon, label, to) in rows {
            let b = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            b.append(&gtk::Image::from_icon_name(themed(icon)));
            let l = gtk::Label::new(Some(&label));
            l.set_xalign(0.0);
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            b.append(&l);
            let row = gtk::ListBoxRow::new();
            row.set_child(Some(&b));
            row.set_widget_name(section);
            match &to {
                Row::Go(Place::Folder(p)) => row.set_tooltip_text(Some(&p.to_string_lossy())),
                Row::Mount(_) => row.set_tooltip_text(Some("Mount and open")),
                Row::Go(Place::Recent) => {}
            }
            self.places.append(&row);
            kept.push(to);
        }
        *self.rows.borrow_mut() = kept;
    }

    /// Mark the row of the place being shown, if it has one.
    fn mark_place(&self) {
        let here = self.place.borrow().clone();
        let idx = self.rows.borrow().iter().position(|r| matches!(r, Row::Go(p) if *p == here));
        match idx.and_then(|i| self.places.row_at_index(i as i32)) {
            Some(r) => self.places.select_row(Some(&r)),
            None => self.places.unselect_all(),
        }
    }

    /// Mount a drive and go there.
    fn mount(self: &Rc<Self>, at: At) {
        let me = Rc::downgrade(self);
        let window: gtk::Window = self.window.clone().upcast();
        glib::spawn_future_local(async move {
            let r = match at {
                At::Folder(p) => Ok(p),
                At::Volume(v) => mounts::mount_volume(&window, &v).await,
                At::Block(dev) => mounts::mount_block(&dev).await,
            };
            let Some(c) = me.upgrade() else { return };
            match r {
                Ok(p) => {
                    // The volume monitor does not report every drive.
                    c.fill_places();
                    c.go(Place::Folder(p), true);
                }
                Err(e) => {
                    c.mark_place();
                    dialogs::error(&window, "Could not mount", &e);
                }
            }
        });
    }

    fn go(self: &Rc<Self>, to: Place, record: bool) {
        let from = self.place.replace(to.clone());
        // Deeper comes in from the right, back up from the left.
        motion::play(
            &self.list_stack,
            match (&from, &to) {
                (Place::Folder(a), Place::Folder(b)) if a == b => "fm-play-fade",
                (Place::Folder(a), Place::Folder(b)) if a.starts_with(b) => "fm-play-back",
                _ => "fm-play-fwd",
            },
        );
        if record && from != to {
            self.back.borrow_mut().push(from);
            self.forward.borrow_mut().clear();
        }
        self.stop_search();
        self.search.set_text("");
        self.searching.set(false);
        self.truncated.set(false);
        self.selection.unselect_all();
        match &to {
            Place::Folder(p) => {
                *self.dir.borrow_mut() = p.clone();
                self.filter_model.set_model(Some(&self.dir_list));
                self.dir_list.set_file(Some(&gio::File::for_path(p)));
                self.crumbs.set_path(p);
                self.title.set_text(&self.req.title);
                let _ = self.state.db.set_window_state("chooser_folder", &p.to_string_lossy());
            }
            Place::Recent => {
                self.filter_model.set_model(Some(&self.recent));
                self.load_recent();
                self.crumbs.set_label("Recent");
            }
        }
        self.results.remove_all();
        self.mark_place();
        self.sync_view();
    }

    /// The folder files are saved to and new folders are made in. Columns can
    /// be several folders below the place they started at.
    fn folder(&self) -> Option<PathBuf> {
        if self.shown_view() == "column" {
            let at = self.column_at.borrow();
            return match &at.1 {
                Some(i) if is_dir(i) => path_of(i),
                _ => Some(at.0.clone()),
            };
        }
        match &*self.place.borrow() {
            Place::Folder(p) => Some(p.clone()),
            Place::Recent => None,
        }
    }

    /// Where the file being saved goes. A search result or a recent file whose
    /// name was taken over is replaced where it is.
    fn save_folder(&self) -> Option<PathBuf> {
        let scattered = self.searching.get() || *self.place.borrow() == Place::Recent;
        if scattered
            && let [one] = self.selected().as_slice()
            && !is_dir(one)
            && self.name.text() == one.display_name()
        {
            return path_of(one).and_then(|p| p.parent().map(Path::to_path_buf));
        }
        self.folder()
    }

    /// Recent files that still exist, newest first.
    fn load_recent(self: &Rc<Self>) {
        self.recent.remove_all();
        let paths = self.state.db.recent_files(60).unwrap_or_default();
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            for p in paths {
                let f = gio::File::for_path(&p);
                let Ok(info) =
                    f.query_info_future(LIST_ATTRS, gio::FileQueryInfoFlags::NONE, glib::Priority::LOW).await
                else {
                    continue;
                };
                let Some(c) = me.upgrade() else { return };
                if *c.place.borrow() != Place::Recent {
                    return;
                }
                info.set_attribute_object("standard::file", &f);
                c.recent.append(&info);
                if c.recent.n_items() >= 40 {
                    break;
                }
            }
        });
    }

    fn step(self: &Rc<Self>, back: bool) {
        let (from, to) = if back { (&self.back, &self.forward) } else { (&self.forward, &self.back) };
        let Some(p) = from.borrow_mut().pop() else { return };
        to.borrow_mut().push(self.place.borrow().clone());
        self.go(p, false);
    }

    fn up(self: &Rc<Self>) {
        let parent = match &*self.place.borrow() {
            Place::Folder(p) => p.parent().map(Path::to_path_buf),
            Place::Recent => None,
        };
        if let Some(p) = parent {
            self.go(Place::Folder(p), true);
        }
    }

    /// Put keyboard focus on the first row once there is one. Focus on the
    /// list itself goes nowhere: Enter did nothing, and Down left the list
    /// for the Cancel button, so Down then Enter cancelled the dialog.
    fn focus_first_row(&self) {
        if self.filter_model.n_items() == 0 {
            return;
        }
        let Some(f) = gtk::prelude::GtkWindowExt::focus(&self.window) else { return };
        let on = |v: &gtk::Widget| &f == v || f.parent().as_ref() == Some(v);
        let list = match self.shown_view().as_str() {
            "list" => Some(self.view.clone().upcast()),
            "grid" => self.grid.widget.child(),
            _ => None,
        };
        if list.is_some_and(|v| on(&v)) {
            self.focus_view();
        }
    }

    fn update_empty(&self) {
        let busy = self.search_run.borrow().is_some();
        let loading =
            !self.searching.get() && matches!(*self.place.borrow(), Place::Folder(_)) && self.dir_list.is_loading();
        let none = self.filter_model.n_items() == 0 && !loading;
        if none {
            let (title, desc) = if busy {
                ("Searching…", "")
            } else if self.searching.get() {
                ("No matches", "Nothing in this folder or the folders in it has that in its name.")
            } else if !self.search.text().is_empty() {
                ("No matches", "Nothing here has that in its name.")
            } else if *self.place.borrow() == Place::Recent {
                ("No recent files", "Files you open in Luma show up here.")
            } else if self.dir_list.error().is_some() {
                ("Can’t open this folder", "You may not have permission to see what’s in it.")
            } else {
                ("Empty folder", "")
            };
            let icon = if self.search.text().is_empty() { "luma-folder-symbolic" } else { "luma-search-symbolic" };
            self.empty.set_icon_name(Some(themed(icon)));
            self.empty.set_title(title);
            self.empty.set_description(Some(desc).filter(|d| !d.is_empty()));
        }
        self.list_stack.set_visible_child_name(if none { "empty" } else { "list" });
    }

    fn selected(&self) -> Vec<gio::FileInfo> {
        if self.shown_view() == "column" {
            return self.column_at.borrow().1.iter().cloned().collect();
        }
        let bits = self.selection.selection();
        (0..bits.size() as u32)
            .filter_map(|n| self.selection.item(bits.nth(n)).and_downcast::<gio::FileInfo>())
            .collect()
    }

    fn on_selection(&self) {
        // Saving: a selected file lends its name.
        if let Mode::Save { .. } = self.req.mode
            && let [one] = self.selected().as_slice()
            && !is_dir(one)
        {
            self.name.set_text(&one.display_name());
        }
        self.update();
    }

    /// Enable the primary button only when it can do something.
    fn update(&self) {
        let sel = self.selected();
        let ok = match &self.req.mode {
            Mode::Open { directory: true, .. } => !sel.is_empty() || self.folder().is_some(),
            Mode::Open { .. } => !sel.is_empty(),
            Mode::Save { .. } => !self.name.text().trim().is_empty() && self.save_folder().is_some(),
            Mode::SaveMany { .. } => self.folder().is_some(),
        };
        self.accept.set_sensitive(ok);
        let scattered = self.searching.get() || *self.place.borrow() == Place::Recent;
        self.status.set_text(&match sel.as_slice() {
            [one] if scattered => {
                path_of(one).and_then(|p| p.parent().map(|d| format!("In {}", tilde(d)))).unwrap_or_default()
            }
            _ if self.searching.get() => {
                results_text(self.results.n_items(), self.search_run.borrow().is_some(), self.truncated.get())
            }
            _ if self.shown_view() == "column" => String::new(),
            _ => {
                let bytes: i64 = sel.iter().filter(|i| !is_dir(i)).map(|i| i.size()).sum();
                super::pane::status_text(self.selection.n_items(), sel.len() as u32, bytes)
            }
        });
        self.nav[0].set_sensitive(!self.back.borrow().is_empty());
        self.nav[1].set_sensitive(!self.forward.borrow().is_empty());
        self.nav[2].set_sensitive(match &*self.place.borrow() {
            Place::Folder(p) => p.parent().is_some(),
            Place::Recent => false,
        });
    }

    /// Double-click or Enter on a row.
    fn activate(self: &Rc<Self>, info: &gio::FileInfo) {
        let Some(p) = path_of(info) else { return };
        if is_dir(info) {
            self.go(Place::Folder(p), true);
            return;
        }
        match &self.req.mode {
            Mode::Open { directory: false, .. } => self.accept(),
            Mode::Save { .. } => {
                self.name.set_text(&info.display_name());
                self.accept();
            }
            _ => {}
        }
    }

    fn accept(self: &Rc<Self>) {
        if !self.accept.is_sensitive() {
            return;
        }
        let folder = self.folder();
        let uri = |p: &Path| gio::File::for_path(p).uri().to_string();
        match self.req.mode.clone() {
            Mode::Open { directory, .. } => {
                let sel = self.selected();
                // One folder selected while picking files: go into it.
                if !directory
                    && let [one] = sel.as_slice()
                    && is_dir(one)
                {
                    if let Some(p) = path_of(one) {
                        self.go(Place::Folder(p), true);
                    }
                    return;
                }
                let paths: Vec<PathBuf> = if directory && sel.is_empty() {
                    folder.into_iter().collect()
                } else {
                    sel.iter().filter(|i| directory == is_dir(i)).filter_map(path_of).collect()
                };
                if paths.is_empty() {
                    return;
                }
                for p in &paths {
                    if !directory {
                        let _ = self.state.db.record_file(p);
                    }
                }
                let uris = paths.iter().map(|p| uri(p)).collect();
                self.finish(Answer::Picked { uris, filter: self.current_filter() });
            }
            Mode::Save { .. } => {
                let Some(dir) = self.save_folder() else { return };
                let name = self.name.text().trim().to_string();
                if let Err(e) = valid_name(&name) {
                    self.name.add_css_class("error");
                    self.name.set_tooltip_text(Some(e));
                    return;
                }
                let target = dir.join(&name);
                let me = self.clone();
                glib::spawn_future_local(async move {
                    let f = gio::File::for_path(&target);
                    let kind = f
                        .query_info_future("standard::type", gio::FileQueryInfoFlags::NONE, glib::Priority::DEFAULT)
                        .await
                        .map(|i| i.file_type())
                        .unwrap_or(gio::FileType::Unknown);
                    match kind {
                        gio::FileType::Directory => me.go(Place::Folder(target), true),
                        gio::FileType::Unknown => me.save_to(vec![target]),
                        _ => {
                            let body = format!(
                                "A file called “{name}” is already in “{}”. Replacing it overwrites what it holds.",
                                dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into())
                            );
                            if crate::ui::dialogs::confirm(
                                me.window.upcast_ref::<gtk::Window>(),
                                "Replace the existing file?",
                                &body,
                                "Replace",
                                true,
                            )
                            .await
                            {
                                me.save_to(vec![target]);
                            }
                        }
                    }
                });
            }
            Mode::SaveMany { names } => {
                let Some(dir) = folder else { return };
                let targets: Vec<PathBuf> = names.iter().map(|n| dir.join(n)).collect();
                let me = self.clone();
                glib::spawn_future_local(async move {
                    let t2 = targets.clone();
                    let clash =
                        gio::spawn_blocking(move || t2.iter().filter(|p| p.exists()).count()).await.unwrap_or(0);
                    if clash > 0 {
                        let body = if clash == 1 {
                            "One of the files is already in this folder. Saving replaces it.".to_string()
                        } else {
                            format!("{clash} of the files are already in this folder. Saving replaces them.")
                        };
                        if !crate::ui::dialogs::confirm(
                            me.window.upcast_ref::<gtk::Window>(),
                            "Replace existing files?",
                            &body,
                            "Replace",
                            true,
                        )
                        .await
                        {
                            return;
                        }
                    }
                    me.save_to(targets);
                });
            }
        }
    }

    fn save_to(&self, targets: Vec<PathBuf>) {
        let uris = targets.iter().map(|p| gio::File::for_path(p).uri().to_string()).collect();
        self.finish(Answer::Picked { uris, filter: self.current_filter() });
    }

    fn finish(&self, a: Answer) {
        let Some(done) = self.done.borrow_mut().take() else { return };
        done(a);
        self.window.close();
    }
}

#[cfg(test)]
mod tests {
    use super::{found_in, plain_label, results_text, valid_name};
    use std::path::Path;

    #[test]
    fn mnemonics_are_dropped() {
        assert_eq!(plain_label("_Open"), "Open");
        assert_eq!(plain_label("Save__As"), "Save_As");
    }

    #[test]
    fn results_say_where_they_are() {
        let root = Path::new("/mnt/storage");
        assert_eq!(found_in(root, Path::new("/mnt/storage/a/b/c.txt")), "a/b");
        assert_eq!(found_in(root, Path::new("/mnt/storage/c.txt")), "/mnt/storage");
    }

    #[test]
    fn results_are_counted() {
        assert_eq!(results_text(0, true, false), "Searching…");
        assert_eq!(results_text(0, false, false), "");
        assert_eq!(results_text(1, false, false), "1 result");
        assert_eq!(results_text(12, true, false), "12 found so far…");
        assert!(results_text(1000, false, true).starts_with("First 1000 results"));
    }

    #[test]
    fn names_are_one_component() {
        assert!(valid_name("report.pdf").is_ok());
        assert!(valid_name("  ").is_err());
        assert!(valid_name("a/b").is_err());
        assert!(valid_name("..").is_err());
    }
}
