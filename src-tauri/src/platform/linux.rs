//! Linux child-webview placement.
//!
//! tauri-runtime-wry creates every child webview inside the window's default GtkBox,
//! packed to expand into it: two webviews split the window vertically and `set_bounds`
//! does nothing for them (wry only honours bounds for a GtkFixed parent). Mix lays its
//! chrome, pages, sidebar and overlays out by absolute bounds, so each webview is moved
//! out of the box into one GtkFixed added to that same box, and from then on bounds are
//! applied with GTK placement and allocation directly.
//!
//! All of this runs on the GTK main thread inside `with_webview`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use gtk::glib::WeakRef;
use gtk::prelude::*;
use tauri::{Position, Rect, Size, Webview, WebviewBuilder, Window, Wry};
use webkit2gtk::{SettingsExt as _, WebViewExt as _};

/// The GtkFixed the child webviews sit in.
///
/// GtkFixed reports its preferred size as the bounding box of its children, and every
/// child carries a size request equal to the space the layout just gave it. The GtkBox
/// around it then passes that up as the toplevel's minimum size, so the window's minimum
/// size became whatever size it last had: it could grow but never shrink again, and after
/// a maximize the compositor could not restore the smaller size (a toggle flipped the
/// window state - dragging stopped and resumed - while the picture stayed the same size).
/// This subclass reports no preferred size of its own; the fixed still fills the box
/// (packed to expand) and still allocates its children from their own requests and
/// positions, so only the minimum-size propagation goes away.
///
/// All four measurement entry points have to be overridden. GtkBox asks a vertical child
/// for its height-at-a-given-width (`get_preferred_height_for_width`), and the default
/// gtk-rs implementation of that vfunc delegates to the parent class - GtkFixed - which
/// walks the children again and brings the whole lock straight back. Overriding only
/// `preferred_width`/`preferred_height` left the window minimum exactly where it was.
mod panel {
    use gtk::glib;
    use gtk::subclass::prelude::*;

    glib::wrapper! {
        pub struct Panel(ObjectSubclass<imp::Panel>) @extends gtk::Fixed, gtk::Container, gtk::Widget, @implements gtk::Buildable;
    }

    impl Panel {
        pub fn new() -> Self {
            glib::Object::new()
        }
    }

    mod imp {
        use super::*;

        #[derive(Default)]
        pub struct Panel;

        #[glib::object_subclass]
        impl ObjectSubclass for Panel {
            const NAME: &'static str = "MixPanel";
            type Type = super::Panel;
            type ParentType = gtk::Fixed;
        }

        impl ObjectImpl for Panel {}

        impl WidgetImpl for Panel {
            fn preferred_width(&self) -> (i32, i32) {
                (0, 0)
            }

            fn preferred_height(&self) -> (i32, i32) {
                (0, 0)
            }

            fn preferred_width_for_height(&self, _height: i32) -> (i32, i32) {
                (0, 0)
            }

            fn preferred_height_for_width(&self, _width: i32) -> (i32, i32) {
                (0, 0)
            }
        }

        impl ContainerImpl for Panel {}

        impl FixedImpl for Panel {}
    }
}

thread_local! {
    /// The GTK widget behind each webview, by webview label, so one webview can be
    /// restacked against another without a round trip through the event loop. Weak,
    /// because a closed webview's widget is destroyed when Tauri drops its handle.
    static VIEWS: RefCell<HashMap<String, WeakRef<gtk::Widget>>> = RefCell::new(HashMap::new());
}

/// Adds a child webview and moves it into the window's GtkFixed.
pub fn add_child(
    win: &Window,
    builder: WebviewBuilder<Wry>,
    position: Position,
    size: Size,
) -> tauri::Result<Webview> {
    let webview = win.add_child(builder, position, size)?;
    let label = webview.label().to_string();
    let rect = Rect { position, size };
    if let Err(err) = webview.with_webview(move |platform| {
        let view = platform.inner();
        disable_smooth_scrolling(&view);
        // A bounds call can arrive before this message and have attached the webview
        // already, with newer bounds than the ones given at creation.
        if view
            .parent()
            .is_some_and(|parent| parent.dynamic_cast_ref::<gtk::Fixed>().is_some())
        {
            remember(&label, &view);
            return;
        }
        match ensure_fixed(&view) {
            Some(fixed) => {
                apply(&fixed, &view, rect);
                remember(&label, &view);
            }
            None => crate::logging::warn(&format!(
                "child webview {label} is not inside the window box"
            )),
        }
    }) {
        crate::logging::warn(&format!("linux: adopting a webview failed: {err}"));
    }
    Ok(webview)
}

/// Whether the one-time "smooth scrolling off" log line has been written.
static SMOOTH_OFF_LOGGED: AtomicBool = AtomicBool::new(false);

/// Turns off WebKitGTK's animated wheel scrolling on one webview.
///
/// WebKitGTK enables `enable-smooth-scrolling` (`ScrollAnimatorEnabled`) by default, and
/// with it every wheel tick goes through `ScrollingEffectsController::handleWheelEvent`
/// into `startAnimatedScrollToDestination`: the scroll position only changes later, when
/// a rendering update services the animation (`Document::runScrollSteps`), never while
/// the wheel event is being handled. A page whose tick has not moved by the next task
/// therefore looks as if the web engine dropped it, and anything that checks or corrects
/// the scroll position right after the event races the animation. With the setting off
/// the same function takes the `immediateScrollBy` branch and a notch is applied before
/// the event handler returns, which is what WebView2 does on Windows.
///
/// Called from `with_webview`, i.e. on the GTK main thread, once per child webview;
/// WebKitGTK hands each webview its own settings object, so the webviews already created
/// keep whatever they had.
fn disable_smooth_scrolling(view: &webkit2gtk::WebView) {
    // `gtk::prelude::WidgetExt` also has a `settings()` method, so name the WebKit trait.
    let Some(settings) = webkit2gtk::WebViewExt::settings(view) else {
        return;
    };
    if settings.enables_smooth_scrolling() {
        settings.set_enable_smooth_scrolling(false);
        if !SMOOTH_OFF_LOGGED.swap(true, Ordering::Relaxed) {
            crate::logging::info(
                "webkit input: smooth scrolling off (wheel ticks scroll immediately; WebKitGTK enables the scroll animator by default)",
            );
        }
    }
}

/// Moves and resizes a child webview.
pub fn set_bounds(webview: &Webview, rect: Rect) -> tauri::Result<()> {
    let label = webview.label().to_string();
    webview.with_webview(move |platform| {
        let view = platform.inner();
        match ensure_fixed(&view) {
            Some(fixed) => {
                apply(&fixed, &view, rect);
                remember(&label, &view);
            }
            None => crate::logging::warn("a webview has no box or fixed container to sit in"),
        }
    })
}

/// Puts one child webview directly underneath another, for the picture-in-picture style
/// live thumbnail capture.
///
/// Both webviews own a GdkWindow inside the toplevel, so their stacking order is a GDK
/// window restack. On a GtkFixed the child list order alone would not move an already
/// realised window.
pub fn place_below(webview: &Webview, above: &Webview) {
    let above_label = above.label().to_string();
    if let Err(err) = webview.with_webview(move |platform| {
        let view = platform.inner();
        let Some(above_widget) = widget_for(&above_label) else {
            return;
        };
        let (Some(window), Some(above_window)) = (view.window(), above_widget.window()) else {
            return;
        };
        window.restack(Some(&above_window), false);
    }) {
        crate::logging::warn(&format!("linux: restacking a webview failed: {err}"));
    }
}

fn remember<W: IsA<gtk::Widget>>(label: &str, view: &W) {
    let widget: gtk::Widget = view.clone().upcast();
    VIEWS.with(|views| {
        views
            .borrow_mut()
            .insert(label.to_string(), gtk::glib::ObjectExt::downgrade(&widget));
    });
}

fn widget_for(label: &str) -> Option<gtk::Widget> {
    VIEWS.with(|views| views.borrow().get(label).and_then(|weak| weak.upgrade()))
}

/// The GtkFixed for this window: the webview's current parent, the one already added to
/// the box, or a newly created one; the webview is moved into it when it is still in the
/// box.
fn ensure_fixed<W: IsA<gtk::Widget>>(view: &W) -> Option<gtk::Fixed> {
    let parent = view.parent()?;
    if let Some(fixed) = parent.dynamic_cast_ref::<gtk::Fixed>() {
        return Some(fixed.clone());
    }
    let vbox = parent.dynamic_cast_ref::<gtk::Box>()?;
    let existing = vbox
        .children()
        .into_iter()
        .find_map(|child| child.dynamic_cast::<gtk::Fixed>().ok());
    let fixed = match existing {
        Some(fixed) => fixed,
        None => {
            let fixed: gtk::Fixed = panel::Panel::new().upcast();
            vbox.pack_start(&fixed, true, true, 0);
            fixed.show();
            fixed
        }
    };
    let visible = view.is_visible();
    // WebKitGTK gives every webview its own GdkWindow and paints the page onto it, leaving
    // transparent page areas untouched. Without app-paintable GTK clears that window with
    // the theme's background (white in the default light theme) first, so an overlay that
    // asked for a transparent background showed it as white in its rounded corners and
    // gaps. The RGBA visual lets the alpha that WebKit does paint survive compositing; the
    // window's transparent flag does not reach this child window. Both only take effect on
    // GDK's realise, and GTK keeps the visual a widget was realised with, so a widget that
    // was already on screen (an overlay opened over a shown window) is unrealised first and
    // re-realises with the alpha visual when it goes back into the fixed.
    let visual = view.screen().and_then(|screen| screen.rgba_visual());
    vbox.remove(view);
    let widget: &gtk::Widget = view.upcast_ref();
    if let Some(visual) = visual.as_ref() {
        if widget.is_realized() {
            widget.unrealize();
        }
        widget.set_app_paintable(true);
        widget.set_visual(Some(visual));
    }
    fixed.put(view, 0, 0);
    if visible {
        view.show_all();
    }
    Some(fixed)
}

/// The window-manager state GDK holds for the toplevel this webview sits in, as
/// `(maximized, fullscreen)`.
///
/// tao's own answers are cached requests: `is_fullscreen` repeats the last value passed
/// to `set_fullscreen` even when the compositor never applied it or the window left
/// fullscreen some other way, so a toggle based on it flips a value nobody can see and
/// the next press is needed just to ask again. GDK records the state the toplevel
/// actually has on the toplevel's GdkWindow, and the webview is a widget inside it.
///
/// The answer comes back through a channel because `with_webview` runs on the GTK main
/// thread: called from a command thread it is queued, and only the main thread runs it
/// synchronously. The timeout keeps a stalled main loop from hanging a click; callers
/// fall back to tao's cached answer when this returns `None`.
pub fn window_state(webview: &Webview) -> Option<(bool, bool)> {
    with_gdk_window(webview, |window| {
        let flags = window.state();
        (
            flags.contains(gtk::gdk::WindowState::MAXIMIZED),
            flags.contains(gtk::gdk::WindowState::FULLSCREEN),
        )
    })
}

/// The GDK backend last probed on the main thread: 0 not probed yet, 1 x11, 2 wayland,
/// 3 another GDK backend, 4 no display.
static BACKEND: AtomicU8 = AtomicU8::new(0);

/// Probes the GDK backend in use and caches it.
///
/// This must run on the GTK main thread: `gdk::Display::default()` asserts that, and the
/// session writer runs on a command thread - every tab change there panicked with "GDK
/// may only be used from the main thread" before the answer was cached. Everything else
/// reads the cache instead of asking GDK again.
pub fn probe_backend() {
    let code = match gtk::gdk::Display::default() {
        Some(display) => match display.type_().name() {
            "GdkX11Display" => 1,
            "GdkWaylandDisplay" => 2,
            _ => 3,
        },
        None => 4,
    };
    BACKEND.store(code, Ordering::Release);
}

/// The GDK backend in use, as `"wayland"`, `"x11"`, `"other"`, `"none"` or `"unknown"`
/// before [`probe_backend`] has run.
pub fn display_backend() -> &'static str {
    match BACKEND.load(Ordering::Acquire) {
        1 => "x11",
        2 => "wayland",
        3 => "other",
        4 => "none",
        _ => "unknown",
    }
}

/// Whether the desktop lets a window know where it is and ask to be put back there.
///
/// Wayland deliberately does neither: the compositor places every new toplevel, ignores
/// move requests and reports (0, 0) for an origin. Mix then keeps the size and leaves
/// the position alone instead of pretending it can restore one.
pub fn positions_available() -> bool {
    display_backend() != "wayland"
}

/// The toplevel's origin on screen, in physical pixels, straight from GDK.
///
/// tao's `outer_position` is built from `GdkWindow::frame_extents()`, whose origin is
/// the shadow margin of a client-decorated window - always (0, 0) for Mix - so every
/// session was saved at the corner and asked for it on the next start. GDK's own origin
/// is the real place under X11. Wayland has none to report, so `None`.
pub fn window_position(webview: &Webview, scale: f64) -> Option<(i32, i32)> {
    if !positions_available() {
        return None;
    }
    let (x, y) = with_gdk_window(webview, |window| {
        let (x, y, _) = window.origin();
        (x, y)
    })?;
    let scale = if scale > 0.0 { scale } else { 1.0 };
    Some((
        (x as f64 * scale).round() as i32,
        (y as f64 * scale).round() as i32,
    ))
}

/// Runs `read` on the GdkWindow of the toplevel on the GTK main thread and waits up to
/// half a second for the answer.
fn with_gdk_window<T: Send + 'static>(
    webview: &Webview,
    read: impl FnOnce(&gtk::gdk::Window) -> T + Send + 'static,
) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    webview
        .with_webview(move |platform| {
            let value = platform
                .inner()
                .toplevel()
                .and_then(|toplevel| toplevel.window())
                .map(|window| read(&window));
            let _ = tx.send(value);
        })
        .ok()?;
    rx.recv_timeout(std::time::Duration::from_millis(500))
        .ok()
        .flatten()
}

fn apply<W: IsA<gtk::Widget>>(fixed: &gtk::Fixed, view: &W, rect: Rect) {
    let scale = view.scale_factor() as f64;
    let position = rect.position.to_logical::<i32>(scale);
    let size = rect.size.to_logical::<i32>(scale);
    let width = size.width.max(1);
    let height = size.height.max(1);
    view.set_size_request(width, height);
    fixed.move_(view, position.x, position.y);
    view.size_allocate(&gtk::Allocation::new(position.x, position.y, width, height));
}
