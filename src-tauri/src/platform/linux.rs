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

use gtk::glib::WeakRef;
use gtk::prelude::*;
use tauri::{Position, Rect, Size, Webview, WebviewBuilder, Window, Wry};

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
            let fixed = gtk::Fixed::new();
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
    // window's transparent flag does not reach this child window.
    let visual = view.screen().and_then(|screen| screen.rgba_visual());
    vbox.remove(view);
    let widget: &gtk::Widget = view.upcast_ref();
    widget.set_app_paintable(true);
    if !widget.is_realized() {
        if let Some(visual) = visual.as_ref() {
            widget.set_visual(Some(visual));
        }
    }
    fixed.put(view, 0, 0);
    if visible {
        view.show_all();
    }
    Some(fixed)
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
