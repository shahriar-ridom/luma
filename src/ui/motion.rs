//! Movement shared by every window: arrival animations that can be played
//! again and again, smooth wheel scrolling, and progress bars that glide.
//!
//! All of it stands still when the desktop turns animations off. GTK does
//! that for CSS and libadwaita animations by itself.

use adw::prelude::*;
use gtk::{gdk, glib};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

/// How quickly a scroll closes in on its target, in seconds: about 95% of
/// the way after three of these.
const SCROLL_TAU: f64 = 0.06;
/// Progress is reported about every 140 ms; a glide lasts until the next one.
const GLIDE_MS: u32 = 180;

fn enabled(w: &impl IsA<gtk::Widget>) -> bool {
    w.settings().is_gtk_enable_animations()
}

/// Play the CSS animation `name` on `w` from its start. The stylesheet has it
/// twice, as `<name>-a` and `<name>-b`: GTK only restarts an animation when
/// its name changes. (Taking a class off and putting it back a frame later
/// restarts it too, but shows the finished state in between, a flicker.)
pub fn play(w: &impl IsA<gtk::Widget>, name: &str) {
    let (a, b) = (format!("{name}-a"), format!("{name}-b"));
    let next = if w.has_css_class(&a) { &b } else { &a };
    // Whatever else was played here has to go, or the later rule would win.
    for c in w.css_classes() {
        if c.starts_with("fm-play-") && c != next.as_str() {
            w.remove_css_class(&c);
        }
    }
    w.add_css_class(next);
}

/// Have a popover grow out of its button each time it opens.
pub fn pop_in(pop: &gtk::Popover) {
    pop.connect_map(|p| play(p, "fm-play-pop"));
}

/// Move a progress bar to `to` instead of jumping there.
pub fn glider(bar: &gtk::ProgressBar) -> adw::TimedAnimation {
    let target = adw::PropertyAnimationTarget::new(bar, "fraction");
    let anim = adw::TimedAnimation::new(bar, 0.0, 0.0, GLIDE_MS, target);
    anim.set_easing(adw::Easing::Linear);
    anim
}

pub fn glide(anim: &adw::TimedAnimation, from: f64, to: f64) {
    if (anim.value_to() - to).abs() < f64::EPSILON {
        return;
    }
    anim.pause();
    // A step back is a new task, not progress.
    anim.set_value_from(if to < from { to } else { from });
    anim.set_value_to(to);
    anim.play();
}

struct Scroll {
    adj: gtk::Adjustment,
    target: f64,
    /// The value set last, to notice someone else moving the view.
    last: f64,
    time: i64,
}

fn limits(a: &gtk::Adjustment) -> (f64, f64) {
    (a.lower(), (a.upper() - a.page_size()).max(a.lower()))
}

/// The view a wheel step at `hit` should move, or `None` to leave the event
/// to GTK: over controls that use the wheel themselves, or nothing to scroll.
fn scrollable(hit: gtk::Widget, dy: f64, moving: Option<&gtk::Adjustment>) -> Option<gtk::Adjustment> {
    let mut at = Some(hit);
    while let Some(w) = at {
        if w.is::<gtk::Range>() || w.is::<gtk::SpinButton>() || w.is::<gtk::DropDown>() {
            return None;
        }
        if let Some(sw) = w.downcast_ref::<gtk::ScrolledWindow>()
            && sw.policy().1 != gtk::PolicyType::Never
        {
            let a = sw.vadjustment();
            let (lo, hi) = limits(&a);
            let room = if dy < 0.0 { a.value() > lo + 0.5 } else { a.value() < hi - 0.5 };
            // Still settling at its end: don't pass the wheel on mid-movement.
            if room || moving == Some(&a) {
                return Some(a);
            }
        }
        at = w.parent();
    }
    None
}

/// Where a scroll `dt` seconds later is, starting at `value`.
fn ease(value: f64, target: f64, dt: f64) -> f64 {
    let next = value + (target - value) * (1.0 - (-dt / SCROLL_TAU).exp());
    if (target - next).abs() < 0.5 { target } else { next }
}

/// Wheel steps glide instead of jumping, in every scrolled view of `window`
/// and the dialogs inside it. Touchpads already scroll smoothly and are left
/// to GTK, as is the wheel with a modifier held (zoom, sideways).
pub fn smooth_scroll(window: &(impl IsA<gtk::Window> + IsA<gtk::Widget>)) {
    let state: Rc<RefCell<Option<Scroll>>> = Rc::default();
    // Scroll events carry no position, and asking the device for one can end
    // the program on X11: remember where the pointer moved last.
    let pointer: Rc<Cell<Option<(f64, f64)>>> = Rc::default();
    let track = gtk::EventControllerMotion::new();
    track.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (p, p2, p3) = (pointer.clone(), pointer.clone(), pointer.clone());
    track.connect_enter(move |_, x, y| p.set(Some((x, y))));
    track.connect_motion(move |_, x, y| p2.set(Some((x, y))));
    track.connect_leave(move |_| p3.set(None));
    window.add_controller(track);
    let ctl = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    ctl.set_propagation_phase(gtk::PropagationPhase::Capture);
    let win = window.upcast_ref::<gtk::Window>().downgrade();
    ctl.connect_scroll(move |c, _, dy| {
        use gdk::ModifierType as M;
        let Some(win) = win.upgrade() else { return glib::Propagation::Proceed };
        let held = c.current_event_state().intersects(M::CONTROL_MASK | M::SHIFT_MASK | M::ALT_MASK);
        if dy == 0.0 || held || c.unit() != gdk::ScrollUnit::Wheel || !enabled(&win) {
            return glib::Propagation::Proceed;
        }
        let Some(ev) = c.current_event() else { return glib::Propagation::Proceed };
        // Popovers are surfaces of their own, with their own coordinates.
        let here = ev.surface().is_some_and(|s| win.surface().as_ref() == Some(&s));
        let Some((x, y)) = pointer.get().filter(|_| here) else { return glib::Propagation::Proceed };
        let Some(hit) = win.pick(x, y, gtk::PickFlags::DEFAULT) else { return glib::Propagation::Proceed };
        let moving = state.borrow().as_ref().map(|s| s.adj.clone());
        let Some(adj) = scrollable(hit, dy, moving.as_ref()) else { return glib::Propagation::Proceed };
        // The distance GTK itself moves for one step.
        let step = dy * adj.page_size().powf(2.0 / 3.0);
        let (lo, hi) = limits(&adj);
        let mut st = state.borrow_mut();
        let running = st.is_some();
        match st.as_mut().filter(|s| s.adj == adj) {
            Some(s) => {
                // Turning the wheel back reverses at once.
                let base = if (s.target - adj.value()) * step < 0.0 { adj.value() } else { s.target };
                s.target = (base + step).clamp(lo, hi);
            }
            None => {
                let v = adj.value();
                *st = Some(Scroll { target: (v + step).clamp(lo, hi), last: v, time: 0, adj });
            }
        }
        drop(st);
        if !running {
            let state = state.clone();
            win.add_tick_callback(move |_, clock| {
                let now = clock.frame_time();
                let mut slot = state.borrow_mut();
                let Some(s) = slot.as_mut() else { return glib::ControlFlow::Break };
                let dt = if s.time == 0 { 1.0 / 60.0 } else { (now - s.time) as f64 / 1e6 };
                s.time = now;
                let v = s.adj.value();
                // A long list corrects its position as it learns its rows'
                // heights: keep the distance still to go.
                s.target += v - s.last;
                let (lo, hi) = limits(&s.adj);
                s.target = s.target.clamp(lo, hi);
                let next = ease(v, s.target, dt.min(0.1));
                let (adj, done) = (s.adj.clone(), next == s.target);
                // Moving the view runs other code: not while this is borrowed.
                drop(slot);
                adj.set_value(next);
                let mut slot = state.borrow_mut();
                if done {
                    *slot = None;
                    return glib::ControlFlow::Break;
                }
                if let Some(s) = slot.as_mut() {
                    s.last = adj.value();
                }
                glib::ControlFlow::Continue
            });
        }
        glib::Propagation::Stop
    });
    window.add_controller(ctl);
}

#[cfg(test)]
mod tests {
    use super::ease;

    #[test]
    fn scrolling_settles_without_overshooting() {
        let (mut v, mut frames) = (0.0, 0);
        while v != 120.0 {
            let next = ease(v, 120.0, 1.0 / 60.0);
            assert!(next > v && next <= 120.0);
            v = next;
            frames += 1;
        }
        // Under half a second at 60 frames per second.
        assert!((10..30).contains(&frames), "{frames} frames");
        // The same distance in the same time, whatever the frame rate.
        let two = ease(ease(0.0, 100.0, 0.01), 100.0, 0.01);
        assert!((two - ease(0.0, 100.0, 0.02)).abs() < 1e-9);
    }
}
