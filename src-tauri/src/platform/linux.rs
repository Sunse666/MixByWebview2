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

use gtk::prelude::*;
use tauri::{Position, Rect, Size, Webview, WebviewBuilder, Window, Wry};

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
            return;
        }
        match ensure_fixed(&view) {
            Some(fixed) => apply(&fixed, &view, rect),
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
    webview.with_webview(move |platform| {
        let view = platform.inner();
        match ensure_fixed(&view) {
            Some(fixed) => apply(&fixed, &view, rect),
            None => crate::logging::warn("a webview has no box or fixed container to sit in"),
        }
    })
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
    vbox.remove(view);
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
