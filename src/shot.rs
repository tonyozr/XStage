//! Pictures of windows, kept by the X server. RENDER scales, fades and
//! blends them there (PawShell's server on the GPU), so an animation sends
//! places, not pixels.
use crate::{Result, scenes::Id, x::X};
use std::rc::Rc;
use x11rb::{
    connection::Connection,
    protocol::{
        render::{self, ConnectionExt as _, CreatePictureAux, PictOp, Pictformat, Transform},
        xproto::*,
    },
    rust_connection::RustConnection,
};

/// The formats of RENDER's pictures here.
#[derive(Clone, Copy)]
pub struct Formats {
    argb: Pictformat,
    rgb: Pictformat,
}

impl Formats {
    /// None without RENDER, or one that cannot scale (before 0.6) or has no
    /// plain colours (before 0.10).
    pub fn find(c: &RustConnection) -> Option<Self> {
        let known = c.query_extension(render::X11_EXTENSION_NAME.as_bytes());
        if !known.ok()?.reply().ok()?.present {
            return None;
        }
        let version = c.render_query_version(0, 11).ok()?.reply().ok()?;
        if (version.major_version, version.minor_version) < (0, 10) {
            return None;
        }
        let all = c.render_query_pict_formats().ok()?.reply().ok()?.formats;
        let find = |depth, alpha| {
            all.iter()
                .find(|f| {
                    let d = &f.direct;
                    f.type_ == render::PictType::DIRECT
                        && (f.depth, d.alpha_mask) == (depth, alpha)
                        && (d.red_shift, d.green_shift, d.blue_shift) == (16, 8, 0)
                })
                .map(|f| f.id)
        };
        Some(Self {
            argb: find(32, 0xff)?,
            rgb: find(24, 0)?,
        })
    }

    /// The format of what XStage draws at a depth.
    fn of(self, depth: u8) -> Pictformat {
        if depth == 32 { self.argb } else { self.rgb }
    }
}

/// A drawable to composite into.
pub struct Canvas {
    c: Rc<RustConnection>,
    picture: render::Picture,
}

impl Canvas {
    /// None without RENDER.
    pub fn new(x: &X, drawable: Id, depth: u8) -> Result<Option<Self>> {
        let Some(formats) = x.formats else {
            return Ok(None);
        };
        let picture = x.c.generate_id()?;
        let none = CreatePictureAux::new();
        x.c.render_create_picture(picture, drawable, formats.of(depth), &none)?;
        Ok(Some(Self {
            c: x.c.clone(),
            picture,
        }))
    }

    /// Makes `area` see-through.
    pub fn clear(&self, area: &[Rectangle]) -> Result<()> {
        let none = render::Color::default();
        self.c
            .render_fill_rectangles(PictOp::SRC, self.picture, none, area)?;
        Ok(())
    }

    pub fn clip(&self, area: &[Rectangle]) -> Result<()> {
        self.c
            .render_set_picture_clip_rectangles(self.picture, 0, 0, area)?;
        Ok(())
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        let _ = self.c.render_free_picture(self.picture);
    }
}

/// What a window showed.
pub struct Shot {
    canvas: Canvas,
    pub width: u16,
    pub height: u16,
}

impl Shot {
    /// Copies a window's pixels within the server. None without RENDER.
    pub fn take(x: &X, window: Id, g: &GetGeometryReply) -> Result<Option<Self>> {
        let Some(shot) = Self::blank(x, g.width, g.height, |pix| {
            if g.depth != 24 {
                return Ok(());
            }
            // Core X copies between drawables of one depth.
            let gc = x.c.generate_id()?;
            let values = CreateGCAux::new()
                .graphics_exposures(0)
                .subwindow_mode(SubwindowMode::INCLUDE_INFERIORS);
            x.c.create_gc(gc, pix, &values)?;
            let copied =
                x.c.copy_area(window, pix, gc, 0, 0, 0, 0, g.width, g.height)?
                    .check();
            x.c.free_gc(gc)?;
            Ok(copied?)
        })?
        else {
            return Ok(None);
        };
        if g.depth == 32 {
            // Its alpha is left behind: windows are shown opaque.
            let Some(source) = Canvas::new(x, window, 32)? else {
                return Ok(None);
            };
            x.c.render_composite(
                PictOp::SRC,
                source.picture,
                x11rb::NONE,
                shot.canvas.picture,
                0,
                0,
                0,
                0,
                0,
                0,
                g.width,
                g.height,
            )?
            .check()?;
        }
        Ok(Some(shot))
    }

    /// An opaque picture whose pixels `fill` puts into its pixmap.
    fn blank(
        x: &X,
        width: u16,
        height: u16,
        fill: impl FnOnce(Pixmap) -> Result<()>,
    ) -> Result<Option<Self>> {
        let pix = x.c.generate_id()?;
        x.c.create_pixmap(24, pix, x.root, width, height)?;
        let filled = fill(pix);
        let canvas = Canvas::new(x, pix, 24);
        // The picture keeps it.
        x.c.free_pixmap(pix)?;
        filled?;
        Ok(canvas?.map(|canvas| Self {
            canvas,
            width,
            height,
        }))
    }

    /// A smaller copy.
    pub fn reduced(&self, x: &X, width: u16, height: u16) -> Result<Option<Self>> {
        let all = Rectangle {
            x: 0,
            y: 0,
            width,
            height,
        };
        let small = Self::blank(x, width, height, |_| Ok(()))?;
        if let Some(small) = &small {
            self.draw(x, &small.canvas, PictOp::SRC, all, all, 1.)?;
        }
        Ok(small)
    }

    /// Draws it at `to`, any size, within `area`. With `PictOp::SRC` the
    /// rest of the area is left see-through.
    pub fn draw(
        &self,
        x: &X,
        on: &Canvas,
        op: PictOp,
        to: Rectangle,
        area: Rectangle,
        opacity: f32,
    ) -> Result<()> {
        let c = &x.c;
        let fixed = |from: u16, to: u16| (f64::from(from) / f64::from(to.max(1)) * 65536.) as i32;
        let scale = Transform {
            matrix11: fixed(self.width, to.width),
            matrix22: fixed(self.height, to.height),
            matrix33: 1 << 16,
            ..Default::default()
        };
        let source = self.canvas.picture;
        c.render_set_picture_transform(source, scale)?;
        c.render_set_picture_filter(source, b"good", &[])?;
        let mask = if opacity < 1. {
            let mask = c.generate_id()?;
            let color = render::Color {
                alpha: (opacity.max(0.) * 65535.) as u16,
                ..Default::default()
            };
            c.render_create_solid_fill(mask, color)?;
            mask
        } else {
            x11rb::NONE
        };
        c.render_composite(
            op,
            source,
            mask,
            on.picture,
            area.x - to.x,
            area.y - to.y,
            0,
            0,
            area.x,
            area.y,
            area.width,
            area.height,
        )?;
        if mask != x11rb::NONE {
            c.render_free_picture(mask)?;
        }
        Ok(())
    }
}
