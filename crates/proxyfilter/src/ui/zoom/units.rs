//! Converting between the system's logical pixels and the app's zoomed ones.

use gpui_kit::{
    point, px, size, Bounds, FileDropEvent, Pixels, PlatformInput, Point, ScrollDelta, Size,
};

pub(super) fn length(value: Pixels, by: f32) -> Pixels {
    px(f32::from(value) * by)
}

pub(super) fn position(value: Point<Pixels>, by: f32) -> Point<Pixels> {
    point(length(value.x, by), length(value.y, by))
}

pub(super) fn extent(value: Size<Pixels>, by: f32) -> Size<Pixels> {
    size(length(value.width, by), length(value.height, by))
}

pub(super) fn area(value: Bounds<Pixels>, by: f32) -> Bounds<Pixels> {
    Bounds {
        origin: position(value.origin, by),
        size: extent(value.size, by),
    }
}

/// An event as the app should see it: positions and pixel distances divided
/// by the zoom. Line scrolling stays, since lines are already zoomed.
pub(super) fn input(mut event: PlatformInput, zoom: f32) -> PlatformInput {
    let by = 1. / zoom;
    let at = |value: &mut Point<Pixels>| *value = position(*value, by);
    match &mut event {
        PlatformInput::KeyDown(_)
        | PlatformInput::KeyUp(_)
        | PlatformInput::ModifiersChanged(_) => {}
        PlatformInput::MouseDown(e) => at(&mut e.position),
        PlatformInput::MouseUp(e) => at(&mut e.position),
        PlatformInput::MousePressure(e) => at(&mut e.position),
        PlatformInput::MouseMove(e) => at(&mut e.position),
        PlatformInput::MouseExited(e) => at(&mut e.position),
        PlatformInput::Scroll(e) => {
            at(&mut e.position);
            if let ScrollDelta::Pixels(delta) = &mut e.delta {
                at(delta);
            }
        }
        PlatformInput::Pinch(e) => at(&mut e.position),
        PlatformInput::LongPress(e) => {
            at(&mut e.start_position);
            at(&mut e.position);
        }
        PlatformInput::TouchDrag(e) => {
            at(&mut e.start_position);
            at(&mut e.position);
        }
        PlatformInput::BackGesture(e) => at(&mut e.start_position),
        PlatformInput::FileDrop(drop) => match drop {
            FileDropEvent::Entered { position, .. }
            | FileDropEvent::Pending { position }
            | FileDropEvent::Submit { position } => at(position),
            FileDropEvent::Exited | FileDropEvent::Ended => {}
        },
        PlatformInput::Touch(e) => {
            at(&mut e.position);
            if let Some(predicted) = &mut e.predicted_position {
                at(predicted);
            }
        }
    }
    event
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{MouseMoveEvent, ScrollEvent};

    #[test]
    fn pointer_positions_are_divided_by_the_zoom() {
        let moved = input(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(300.), px(150.)),
                ..Default::default()
            }),
            1.5,
        );
        let PlatformInput::MouseMove(moved) = moved else {
            panic!("the kind of event changed");
        };
        assert_eq!(moved.position, point(px(200.), px(100.)));
    }

    #[test]
    fn pixel_scrolling_covers_the_same_screen_distance() {
        let scrolled = input(
            PlatformInput::Scroll(ScrollEvent {
                delta: ScrollDelta::Pixels(point(px(0.), px(40.))),
                ..Default::default()
            }),
            0.5,
        );
        let PlatformInput::Scroll(scrolled) = scrolled else {
            panic!("the kind of event changed");
        };
        let ScrollDelta::Pixels(delta) = scrolled.delta else {
            panic!("the unit changed");
        };
        assert_eq!(delta, point(px(0.), px(80.)));
    }
}
