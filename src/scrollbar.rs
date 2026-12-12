//! A simple always-visible vertical scrollbar that follows a `ScrollHandle`: shows where you are
//! in a long list, and can be dragged or clicked.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::*;

const WIDTH: f32 = 10.0;
const MIN_THUMB: f32 = 28.0;

thread_local! {
    /// Drag state per scrollbar id: distance from the thumb's top to where it was grabbed.
    static DRAGS: RefCell<HashMap<&'static str, Rc<Cell<Option<f32>>>>> = RefCell::new(HashMap::new());
}

fn drag_cell(id: &'static str) -> Rc<Cell<Option<f32>>> {
    DRAGS.with(|d| d.borrow_mut().entry(id).or_default().clone())
}

/// Wrap a scrollable element so a scrollbar is drawn over its right edge.
pub fn with_scrollbar(id: &'static str, handle: ScrollHandle, scroller: impl IntoElement) -> Div {
    div().relative().flex_1().min_h_0().size_full().child(scroller).child(scrollbar(id, handle))
}

pub fn scrollbar(id: &'static str, handle: ScrollHandle) -> impl IntoElement {
    bar(id, handle, false)
}

/// Horizontal bar along the bottom edge (leaves the corner free for the vertical one).
pub fn hscrollbar(id: &'static str, handle: ScrollHandle) -> impl IntoElement {
    bar(id, handle, true)
}

fn bar(id: &'static str, handle: ScrollHandle, horizontal: bool) -> impl IntoElement {
    let drag = drag_cell(id);
    let frame = div().absolute();
    let frame = if horizontal {
        frame.left_0().bottom_0().right(px(WIDTH)).h(px(WIDTH))
    } else {
        frame.top_0().right_0().bottom_0().w(px(WIDTH))
    };
    frame.child(
        canvas(
            |bounds, _, _| bounds,
            move |bounds, _, window, _| {
                let max = f32::from(if horizontal { handle.max_offset().x } else { handle.max_offset().y });
                if max <= 0.5 {
                    return;
                }
                let view_h = f32::from(if horizontal { bounds.size.width } else { bounds.size.height });
                let content_h = view_h + max;
                let thumb_h = (view_h * view_h / content_h).clamp(MIN_THUMB.min(view_h), view_h);
                let track = (view_h - thumb_h).max(1.0);
                let scrolled = (-f32::from(if horizontal { handle.offset().x } else { handle.offset().y })).clamp(0.0, max);
                let thumb_top = scrolled / max * track;

                let dragging = drag.get().is_some();
                let alpha = if dragging { 0.55 } else { 0.30 };
                let thumb = if horizontal {
                    Bounds::new(
                        point(bounds.left() + px(thumb_top), bounds.bottom() - px(WIDTH - 3.0)),
                        size(px(thumb_h), px(5.0)),
                    )
                } else {
                    Bounds::new(
                        point(bounds.right() - px(WIDTH - 3.0), bounds.top() + px(thumb_top)),
                        size(px(5.0), px(thumb_h)),
                    )
                };
                window.paint_quad(quad(
                    thumb,
                    px(3.0),
                    Rgba { r: 0.72, g: 0.76, b: 0.86, a: alpha },
                    px(0.),
                    transparent_black(),
                    BorderStyle::default(),
                ));

                // Mouse: grab the thumb, or click the track to jump there.
                let set_scroll = {
                    let handle = handle.clone();
                    move |top_in_track: f32| {
                        let t = (top_in_track / track).clamp(0.0, 1.0);
                        let o = handle.offset();
                        handle.set_offset(if horizontal { point(px(-t * max), o.y) } else { point(o.x, px(-t * max)) });
                    }
                };
                let top = f32::from(if horizontal { bounds.left() } else { bounds.top() });
                let pos = move |p: Point<Pixels>| f32::from(if horizontal { p.x } else { p.y });
                {
                    let drag = drag.clone();
                    let set_scroll = set_scroll.clone();
                    window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture || ev.button != MouseButton::Left || !bounds.contains(&ev.position) {
                            return;
                        }
                        let y = pos(ev.position) - top;
                        let grab = if y >= thumb_top && y <= thumb_top + thumb_h {
                            y - thumb_top
                        } else {
                            set_scroll(y - thumb_h / 2.0);
                            thumb_h / 2.0
                        };
                        drag.set(Some(grab));
                        window.refresh();
                        cx.stop_propagation();
                    });
                }
                {
                    let drag = drag.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                        let Some(grab) = drag.get() else { return };
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        if ev.pressed_button != Some(MouseButton::Left) {
                            drag.set(None);
                            window.refresh();
                            return;
                        }
                        set_scroll(pos(ev.position) - top - grab);
                        window.refresh();
                        cx.stop_propagation();
                    });
                }
                {
                    let drag = drag.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, _, window, _| {
                        if drag.take().is_some() {
                            window.refresh();
                        }
                    });
                }
            },
        )
        .size_full(),
    )
}
