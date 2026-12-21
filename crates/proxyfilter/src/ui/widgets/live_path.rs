//! Paths for shapes that change every frame, such as live traffic charts.
//!
//! `PathBuilder::build` keeps every tessellated shape so the same shape drawn
//! again is not tessellated twice. A chart that scrolls each second never
//! repeats a shape, so the kept copies only pile up (up to 2048 of them,
//! tens of MiB). These paths are tessellated the same way and never kept.

use gpui_kit::{Path, PathBuilder, Pixels, Point};
use lyon::math::point;
use lyon::tessellation::{
    BuffersBuilder, FillOptions, FillTessellator, FillVertex, StrokeOptions, StrokeTessellator,
    StrokeVertex, VertexBuffers,
};

enum Style {
    Stroke(f32),
    Fill,
}

/// A path built like [`PathBuilder`] but tessellated on every build.
pub struct LivePath {
    style: Style,
    raw: lyon::path::path::Builder,
    open: bool,
}

impl LivePath {
    pub fn stroke(width: Pixels) -> Self {
        Self::new(Style::Stroke(f32::from(width)))
    }

    pub fn fill() -> Self {
        Self::new(Style::Fill)
    }

    fn new(style: Style) -> Self {
        Self {
            style,
            raw: lyon::path::Path::builder(),
            open: false,
        }
    }

    pub fn move_to(&mut self, to: Point<Pixels>) {
        if self.open {
            self.raw.end(false);
        }
        self.raw.begin(point(f32::from(to.x), f32::from(to.y)));
        self.open = true;
    }

    pub fn line_to(&mut self, to: Point<Pixels>) {
        let to = point(f32::from(to.x), f32::from(to.y));
        if self.open {
            self.raw.line_to(to);
        } else {
            self.raw.begin(to);
            self.open = true;
        }
    }

    /// Same argument order as [`PathBuilder::cubic_bezier_to`].
    pub fn cubic_bezier_to(&mut self, to: Point<Pixels>, a: Point<Pixels>, b: Point<Pixels>) {
        let p = |v: Point<Pixels>| point(f32::from(v.x), f32::from(v.y));
        if !self.open {
            self.raw.begin(p(to));
            self.open = true;
            return;
        }
        self.raw.cubic_bezier_to(p(a), p(b), p(to));
    }

    pub fn close(&mut self) {
        if self.open {
            self.raw.end(true);
            self.open = false;
        }
    }

    pub fn build(mut self) -> Option<Path<Pixels>> {
        if self.open {
            self.raw.end(false);
        }
        let path = self.raw.build();
        let mut buf: VertexBuffers<lyon::math::Point, u16> = VertexBuffers::new();
        let done = match self.style {
            Style::Stroke(width) => StrokeTessellator::new().tessellate_path(
                &path,
                &StrokeOptions::default().with_line_width(width),
                &mut BuffersBuilder::new(&mut buf, |v: StrokeVertex| v.position()),
            ),
            Style::Fill => FillTessellator::new().tessellate_path(
                &path,
                &FillOptions::default(),
                &mut BuffersBuilder::new(&mut buf, |v: FillVertex| v.position()),
            ),
        };
        done.ok()?;
        Some(PathBuilder::build_path(buf))
    }
}
