//! Expand a cached preview without changing the client's geometry or WM state.
use crate::{
    Result,
    scenes::Id,
    ui::{Ui, WIDTH},
    x::{Preview, X},
};
use std::time::Instant;
use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::xproto::*,
};

/// The window previews expand in. It stays mapped off the screen between
/// reveals: PawShell's server opens a host window for each one mapped, which
/// takes most of an animation's time.
pub struct Overlay {
    window: Id,
    gc: Gcontext,
}

const AWAY: i32 = -32000;

impl Overlay {
    pub fn new(x: &X) -> Result<Self> {
        let window = x.window(1, 1, true)?;
        x.identify(window, "XStage reveal")?;
        let gc = x.c.generate_id()?;
        x.c.create_gc(gc, window, &CreateGCAux::new().graphics_exposures(0))?;
        let overlay = Self { window, gc };
        overlay.park(x)?;
        x.c.map_window(window)?;
        Ok(overlay)
    }

    pub fn park(&self, x: &X) -> Result<()> {
        let away = ConfigureWindowAux::new().x(AWAY).y(AWAY).width(1).height(1);
        x.c.configure_window(self.window, &away)?;
        x.c.flush()?;
        Ok(())
    }
}

pub struct Reveal {
    pub target: Id,
    pub time: u32,
    pub incoming: Vec<Id>,
    pub from: Rectangle,
    to: Rectangle,
    started: Instant,
    pixels: Vec<u8>,
}

fn frame(from: Rectangle, to: Rectangle, t: f32) -> Rectangle {
    let ease = 1. - (1. - t).powi(3);
    let mix = |a: f32, b: f32| (a + (b - a) * ease).round();
    let arc = 4. * ease * (1. - ease) * ((to.x as f32 - from.x as f32).abs() * 0.11).min(64.);
    Rectangle {
        x: mix(from.x.into(), to.x.into()) as i16,
        y: (mix(from.y.into(), to.y.into()) - arc) as i16,
        width: mix(from.width.into(), to.width.into()) as u16,
        height: mix(from.height.into(), to.height.into()) as u16,
    }
}

impl Reveal {
    pub fn start(x: &X, ui: &Ui, target: Id, time: u32) -> Result<Option<Self>> {
        let (Some(&(card, _, _)), Some(p), Some(&to)) = (
            ui.cards.iter().find(|c| c.1 == target),
            ui.images.get(&target),
            ui.bounds.get(&target),
        ) else {
            return Ok(None);
        };
        if to.width == 0
            || to.height == 0
            || u32::from(to.width) * u32::from(to.height) > 16_000_000
            || usize::from(to.width) * 4 + 32 > x.c.maximum_request_bytes()
            || to.height > i16::MAX as u16
        {
            return Ok(None);
        }
        let g = x.c.get_geometry(card)?.reply()?;
        let from = Rectangle {
            x: g.x.saturating_add(((WIDTH - p.width) / 2) as i16),
            y: g.y.saturating_add((8 + (82 - p.height) / 2) as i16),
            width: p.width,
            height: p.height,
        };
        Ok(Some(Self {
            target,
            time,
            incoming: vec![],
            from,
            to,
            started: Instant::now(),
            pixels: vec![],
        }))
    }

    pub fn draw(&mut self, x: &X, ui: &Ui, overlay: &Overlay) -> Result<bool> {
        let t = self.started.elapsed().as_secs_f32() / 0.19;
        if t >= 1. {
            return Ok(true);
        }
        let Some(p) = ui.images.get(&self.target) else {
            return Ok(true);
        };
        let r = frame(self.from, self.to, t);
        let stride = usize::from(r.width) * 4;
        let rows = (x.c.maximum_request_bytes() - 32) / stride;
        let pix = x.c.generate_id()?;
        x.c.create_pixmap(24, pix, x.root, r.width, r.height)?;
        scale(p, r.width, r.height, &mut self.pixels);
        for (i, data) in self.pixels.chunks(rows * stride).enumerate() {
            x.c.put_image(
                ImageFormat::Z_PIXMAP,
                pix,
                overlay.gc,
                r.width,
                (data.len() / stride) as u16,
                0,
                (i * rows) as i16,
                0,
                24,
                data,
            )?;
        }
        x.c.configure_window(
            overlay.window,
            &ConfigureWindowAux::new()
                .x(i32::from(r.x))
                .y(i32::from(r.y))
                .width(u32::from(r.width))
                .height(u32::from(r.height))
                .stack_mode(StackMode::ABOVE),
        )?;
        x.c.copy_area(
            pix,
            overlay.window,
            overlay.gc,
            0,
            0,
            0,
            0,
            r.width,
            r.height,
        )?;
        x.c.free_pixmap(pix)?;
        x.c.flush()?;
        Ok(false)
    }
}

// Most rows repeat as the preview grows. Copy them as contiguous spans.
fn scale(p: &Preview, width: u16, height: u16, out: &mut Vec<u8>) {
    let w = usize::from(width);
    let h = usize::from(height);
    let sw = usize::from(p.width);
    out.clear();
    out.reserve(w * h * 4);
    let mut last = None;
    for y in 0..h {
        let row = y * usize::from(p.height) / h;
        if last == Some(row) {
            out.extend_from_within(out.len() - w * 4..);
        } else {
            for x in 0..w {
                let offset = (row * sw + x * sw / w) * 4;
                out.extend_from_slice(&p.pixels[offset..offset + 4]);
            }
            last = Some(row);
        }
    }
}

#[test]
fn reveal_endpoints_and_pixels() {
    let a = Rectangle {
        x: 10,
        y: 100,
        width: 2,
        height: 1,
    };
    let b = Rectangle {
        x: -12,
        y: 0,
        width: 4,
        height: 2,
    };
    let dimensions = |r: Rectangle| (r.x, r.y, r.width, r.height);
    assert_eq!(dimensions(frame(a, b, 0.)), dimensions(a));
    assert_eq!(dimensions(frame(a, b, 1.)), dimensions(b));
    let mut out = vec![];
    scale(
        &Preview {
            width: 2,
            height: 1,
            pixels: vec![1, 2, 3, 4, 5, 6, 7, 8],
        },
        4,
        2,
        &mut out,
    );
    assert_eq!(
        out,
        [1, 2, 3, 4, 1, 2, 3, 4, 5, 6, 7, 8, 5, 6, 7, 8].repeat(2)
    );
}
