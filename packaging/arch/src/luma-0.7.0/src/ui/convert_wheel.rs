//! The convert wheel: formats laid out around the pointer, with Customize in
//! the middle. Opened by Ctrl+Alt+clicking files and letting go of the keys.

use gtk::{gdk, glib, prelude::*};
use std::{f64::consts::PI, rc::Rc};

use crate::core::convert::Format;

/// Plate diameter, item and centre sizes, and the room left for the shadow.
const PLATE: i32 = 272;
const ITEM: i32 = 60;
const CORE: i32 = 96;
const PAD: i32 = 28;
/// Most formats on the ring; the rest are in Customize.
pub const MAX_ITEMS: usize = 8;

/// `on_pick(Some(format))` converts right away; `on_pick(None)` opens Customize.
pub fn show(
    parent: &gtk::Widget,
    x: f64,
    y: f64,
    what: &str,
    formats: &[&'static Format],
    on_pick: Rc<dyn Fn(Option<&'static Format>)>,
) {
    let size = PLATE + 2 * PAD;
    let center = f64::from(size) / 2.0;
    let fixed = gtk::Fixed::new();
    fixed.set_size_request(size, size);

    let plate = gtk::Box::new(gtk::Orientation::Vertical, 0);
    plate.add_css_class("fm-wheel-plate");
    plate.set_size_request(PLATE, PLATE);
    plate.set_can_target(false);
    fixed.put(&plate, f64::from(PAD), f64::from(PAD));

    let pop = gtk::Popover::new();
    pop.set_has_arrow(false);
    pop.add_css_class("fm-wheel");
    pop.set_position(gtk::PositionType::Bottom);
    // Centred on the pointer rather than below it.
    pop.set_offset(0, -size / 2);

    // Centre: says what is under the pointer, and opens Customize.
    let title = gtk::Label::new(Some("Customize"));
    title.add_css_class("fm-wheel-title");
    let sub = gtk::Label::new(Some(what));
    sub.add_css_class("fm-wheel-sub");
    sub.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    sub.set_max_width_chars(10);
    let icon = gtk::Image::from_icon_name(crate::application::icons::themed("luma-sliders-symbolic"));
    icon.set_pixel_size(16);
    let core_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
    core_box.set_valign(gtk::Align::Center);
    core_box.append(&icon);
    core_box.append(&title);
    core_box.append(&sub);
    let core = gtk::Button::new();
    core.add_css_class("flat");
    core.add_css_class("fm-wheel-core");
    core.set_child(Some(&core_box));
    core.set_size_request(CORE, CORE);
    core.set_tooltip_text(Some("All formats and options"));
    fixed.put(&core, center - f64::from(CORE) / 2.0, center - f64::from(CORE) / 2.0);
    let (p, cb) = (pop.clone(), on_pick.clone());
    core.connect_clicked(move |_| {
        p.popdown();
        cb(None);
    });

    let rest = (title.clone(), sub.clone(), what.to_string());
    let show_hint = Rc::new(move |hint: Option<&Format>| match hint {
        Some(f) => {
            rest.0.set_text(f.label);
            rest.1.set_text(f.note);
        }
        None => {
            rest.0.set_text("Customize");
            rest.1.set_text(&rest.2);
        }
    });

    let n = formats.len().min(MAX_ITEMS);
    let radius = f64::from(PLATE) / 2.0 - f64::from(ITEM) / 2.0 - 12.0;
    let mut buttons = Vec::new();
    for (i, &fmt) in formats.iter().take(n).enumerate() {
        // Clockwise from the top.
        let a = -PI / 2.0 + 2.0 * PI * i as f64 / n as f64;
        let (bx, by) = (center + radius * a.cos(), center + radius * a.sin());
        let label = gtk::Label::new(Some(fmt.label));
        let b = gtk::Button::new();
        b.set_child(Some(&label));
        b.add_css_class("flat");
        b.add_css_class("fm-wheel-item");
        b.set_size_request(ITEM, ITEM);
        b.set_tooltip_text(Some(&format!("Convert to {} · {}", fmt.label, fmt.note)));
        b.update_property(&[gtk::accessible::Property::Label(&format!("Convert to {}", fmt.label))]);
        fixed.put(&b, bx - f64::from(ITEM) / 2.0, by - f64::from(ITEM) / 2.0);
        let (p, cb) = (pop.clone(), on_pick.clone());
        b.connect_clicked(move |_| {
            p.popdown();
            cb(Some(fmt));
        });
        let hover = gtk::EventControllerMotion::new();
        let h = show_hint.clone();
        hover.connect_enter(move |_, _, _| h(Some(fmt)));
        let h = show_hint.clone();
        hover.connect_leave(move |_| h(None));
        b.add_controller(hover);
        buttons.push(b);
    }

    // A click in the corners, off the round plate, closes the wheel.
    let off = gtk::GestureClick::new();
    let p = pop.clone();
    off.connect_released(move |_, _, x, y| {
        if (x - center).hypot(y - center) > f64::from(PLATE) / 2.0 {
            p.popdown();
        }
    });
    fixed.add_controller(off);

    // 1–8 pick by position.
    let keys = gtk::EventControllerKey::new();
    let bs = buttons.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        let n = key.to_unicode().and_then(|c| c.to_digit(10)).unwrap_or(0) as usize;
        match bs.get(n.wrapping_sub(1)) {
            Some(b) => {
                b.emit_clicked();
                glib::Propagation::Stop
            }
            None => glib::Propagation::Proceed,
        }
    });
    pop.add_controller(keys);

    pop.set_child(Some(&fixed));
    pop.set_parent(parent);
    pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    pop.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    pop.popup();
    // Items grow into place once the wheel is on screen.
    let p = pop.downgrade();
    glib::idle_add_local_once(move || {
        if let Some(p) = p.upgrade() {
            p.add_css_class("open");
        }
    });
    if let Some(b) = buttons.first() {
        b.grab_focus();
    }
}
