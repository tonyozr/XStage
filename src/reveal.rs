//! Fly the pictures of a scene's windows between its card and their places
//! on the screen, without changing the clients' geometry or WM state.
use crate::{
    Result,
    scenes::Id,
    shot::{Canvas, Shot},
    ui::Ui,
    x::X,
};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};
use x11rb::{
    connection::RequestConnection,
    protocol::{render::PictOp, xproto::*},
};

/// A window pictures fly in. It stays mapped off the screen between
/// flights: PawShell's server opens a host window for each one mapped, which
/// takes most of an animation's time.
pub struct Overlay {
    pub window: Id,
    /// None without RENDER: then nothing flies.
    canvas: Option<Canvas>,
    depth: u8,
    size: (u16, u16),
    away: bool,
    /// The window it stays right under, or it is over all.
    under: Option<Id>,
}

const AWAY: i32 = -32000;

impl Overlay {
    pub fn new(x: &X, title: &str) -> Result<Self> {
        let window = x.card(1, 1)?;
        x.identify(window, title)?;
        let depth = x.depth();
        if depth == 32 {
            use x11rb::protocol::shape::{self, ConnectionExt as _, SK, SO};
            if x.c
                .extension_information(shape::X11_EXTENSION_NAME)?
                .is_some()
            {
                // Clicks go to what is under it.
                let order = ClipOrdering::UNSORTED;
                x.c.shape_rectangles(SO::SET, SK::INPUT, order, window, 0, 0, &[])?;
            }
        } else {
            // Growing must not flash the background before the next frame.
            let bare = ChangeWindowAttributesAux::new().background_pixmap(x11rb::NONE);
            x.c.change_window_attributes(window, &bare)?;
        }
        let mut overlay = Self {
            window,
            canvas: Canvas::new(x, window, depth)?,
            depth,
            size: (1, 1),
            away: false,
            under: None,
        };
        overlay.fit(x)?;
        overlay.park(x)?;
        x.c.map_window(window)?;
        Ok(overlay)
    }

    pub fn destroy(self, x: &X) -> Result<()> {
        drop(self.canvas);
        x.c.destroy_window(self.window)?;
        Ok(())
    }

    /// See-through, it is as large as the screen and pictures move within
    /// it: a host resizes windows a frame or so later than it paints them,
    /// which shows as an edge along a picture that shrinks.
    fn fit(&mut self, x: &X) -> Result<()> {
        if self.depth == 32 {
            let root = x.c.get_geometry(x.root)?.reply()?;
            if self.size != (root.width, root.height) {
                self.size = (root.width, root.height);
                let size = ConfigureWindowAux::new()
                    .width(u32::from(root.width))
                    .height(u32::from(root.height));
                x.c.configure_window(self.window, &size)?;
            }
        }
        Ok(())
    }

    pub fn park(&mut self, x: &X) -> Result<()> {
        if self.depth == 32 {
            x.c.clear_area(false, self.window, 0, 0, 0, 0)?;
        }
        let mut away = ConfigureWindowAux::new().x(AWAY).y(AWAY);
        if self.depth != 32 {
            away = away.width(1).height(1);
        }
        x.c.configure_window(self.window, &away)?;
        self.away = true;
        Ok(())
    }

    fn stacked(&self) -> ConfigureWindowAux {
        let place = ConfigureWindowAux::new();
        match self.under {
            Some(w) => place.sibling(w).stack_mode(StackMode::BELOW),
            None => place.stack_mode(StackMode::ABOVE),
        }
    }

    pub fn raise(&self, x: &X) -> Result<()> {
        x.c.configure_window(self.window, &self.stacked())?;
        Ok(())
    }

    /// Keeps it right under a window from now on, or over all.
    pub fn put_under(&mut self, x: &X, window: Option<Id>) -> Result<()> {
        self.under = window.and_then(|w| x.frame(w));
        self.raise(x)
    }

    /// Puts pictures on the screen, bottom to top, in place of those before.
    fn show(&mut self, x: &X, pictures: &[(&Shot, Rectangle)], opacity: f32) -> Result<()> {
        let place = self.stacked();
        if self.depth == 32 && self.away {
            self.fit(x)?;
        }
        let Some(canvas) = &self.canvas else {
            return Ok(());
        };
        let area = |width, height| Rectangle {
            x: 0,
            y: 0,
            width,
            height,
        };
        if self.depth == 32 {
            // The first one also wipes away the frame before, at once.
            // Pictures are drawn only where they are: around one, some
            // servers (glamor) see an opaque picture as black, and faded,
            // the whole screen would darken.
            let all = area(self.size.0, self.size.1);
            for (i, &(shot, r)) in pictures.iter().enumerate() {
                let op = if i == 0 {
                    canvas.clear(&around(all, r))?;
                    PictOp::SRC
                } else {
                    PictOp::OVER
                };
                shot.draw(x, canvas, op, r, r, opacity)?;
            }
            if self.away {
                x.c.configure_window(self.window, &place.x(0).y(0))?;
            }
        } else if let Some(&(shot, r)) = pictures.last() {
            // Opaque: as large as the picture, so there is just one.
            let place = place
                .x(i32::from(r.x))
                .y(i32::from(r.y))
                .width(u32::from(r.width))
                .height(u32::from(r.height));
            x.c.configure_window(self.window, &place)?;
            let all = area(r.width, r.height);
            shot.draw(x, canvas, PictOp::SRC, all, all, 1.)?;
        }
        self.away = false;
        Ok(())
    }

    /// Whether pictures can go little by little.
    fn fades(&self) -> bool {
        self.depth == 32
    }
}

/// What of `all` lies outside `r`: up to four rectangles.
fn around(all: Rectangle, r: Rectangle) -> Vec<Rectangle> {
    let edges = |r: Rectangle| {
        let (x, y) = (i32::from(r.x), i32::from(r.y));
        (x, y, x + i32::from(r.width), y + i32::from(r.height))
    };
    let (left, top, right, bottom) = edges(all);
    let (l, t, rr, b) = edges(r);
    let (l, rr) = (l.clamp(left, right), rr.clamp(left, right));
    let (t, b) = (t.clamp(top, bottom), b.clamp(top, bottom));
    let rect = |x0: i32, y0: i32, x1: i32, y1: i32| Rectangle {
        x: x0 as i16,
        y: y0 as i16,
        width: (x1 - x0) as u16,
        height: (y1 - y0) as u16,
    };
    if l >= rr || t >= b {
        return vec![all];
    }
    [
        rect(left, top, right, t),
        rect(left, b, right, bottom),
        rect(left, t, l, b),
        rect(rr, t, right, b),
    ]
    .into_iter()
    .filter(|r| r.width > 0 && r.height > 0)
    .collect()
}

/// How far a spring that does not overshoot has got, `t` seconds after it
/// was let go: the original's windows move so.
fn spring(t: f32) -> f32 {
    let t = 32. * t;
    1. - (1. + t) * (-t).exp()
}

/// A window's picture between two places.
struct Part {
    id: Id,
    from: Rectangle,
    to: Rectangle,
    shot: Rc<Shot>,
}

/// The pictures of a scene's windows, bottom to top.
pub struct Flight {
    parts: Vec<Part>,
    /// From when the first frame was on the screen: that one takes longer,
    /// and the pictures must not jump ahead for it.
    started: Option<Instant>,
    drawn: bool,
}

const DURATION: Duration = Duration::from_millis(250);
/// How long a picture that has arrived takes to go.
const FADE: Duration = Duration::from_millis(170);

fn frame(from: Rectangle, to: Rectangle, ease: f32) -> Rectangle {
    let mix = |a: f32, b: f32| (a + (b - a) * ease).round();
    Rectangle {
        x: mix(from.x.into(), to.x.into()) as i16,
        y: mix(from.y.into(), to.y.into()) as i16,
        width: mix(from.width.into(), to.width.into()).max(1.) as u16,
        height: mix(from.height.into(), to.height.into()).max(1.) as u16,
    }
}

/// Where a window's picture is within the place of its scene's preview.
fn within(slot: Rectangle, shot: &Shot) -> Rectangle {
    let (w, h) = crate::ui::fit(shot.width.into(), shot.height.into());
    let (width, height) = ((w as u16).min(slot.width), (h as u16).min(slot.height));
    Rectangle {
        x: slot.x + ((slot.width - width) / 2) as i16,
        y: slot.y + ((slot.height - height) / 2) as i16,
        width,
        height,
    }
}

impl Flight {
    /// Of windows that are where they were last seen, bottom to top.
    /// None without a whole picture: a card's small one enlarged to a
    /// window is a blur, so there is rather no animation.
    pub fn new(ui: &Ui, windows: &[Id]) -> Option<Self> {
        let part = |id: &Id| {
            let at = *ui.bounds.get(id)?;
            let shot = ui.images.get(id)?.whole()?;
            Some(Part {
                id: *id,
                from: at,
                to: at,
                shot,
            })
        };
        let parts: Vec<Part> = windows.iter().filter_map(part).collect();
        (!parts.is_empty()).then(|| Self {
            parts,
            started: None,
            drawn: false,
        })
    }

    /// Sends the pictures from a card to where they are now.
    pub fn enter(&mut self, slot: Rectangle) {
        for p in &mut self.parts {
            p.from = within(slot, &p.shot);
        }
    }

    /// Sends each picture to the card `slot` tells for its window, from the
    /// start. Those without one go at once; false if none is left.
    pub fn leave(&mut self, slot: impl Fn(Id) -> Option<Rectangle>) -> bool {
        self.parts.retain_mut(|p| {
            let slot = slot(p.id);
            if let Some(slot) = slot {
                p.to = within(slot, &p.shot);
            }
            slot.is_some()
        });
        self.started = None;
        self.drawn = false;
        !self.parts.is_empty()
    }

    fn show(&self, x: &X, overlay: &mut Overlay, ease: f32, opacity: f32) -> Result<()> {
        let at = |p: &Part| frame(p.from, p.to, ease);
        let pictures: Vec<_> = self.parts.iter().map(|p| (&*p.shot, at(p))).collect();
        overlay.show(x, &pictures, opacity)
    }

    /// Draws the pictures where they are now. True once they have arrived.
    pub fn draw(&mut self, x: &X, overlay: &mut Overlay) -> Result<bool> {
        if !self.drawn {
            self.drawn = true;
            self.show(x, overlay, 0., 1.)?;
            return Ok(false);
        }
        let elapsed = self.started.get_or_insert_with(Instant::now).elapsed();
        let there = elapsed >= DURATION;
        let ease = if there {
            1.
        } else {
            spring(elapsed.as_secs_f32())
        };
        self.show(x, overlay, ease, 1.)?;
        Ok(there)
    }

    /// Lets the pictures go at their place, `since` that began. True once
    /// they are gone.
    fn fade(&self, x: &X, overlay: &mut Overlay, since: Duration) -> Result<bool> {
        if !overlay.fades() || since >= FADE {
            return Ok(true);
        }
        self.show(x, overlay, 1., 1. - spring(since.as_secs_f32()))?;
        Ok(false)
    }

    /// What becomes of pictures that arrived at `at`: they stay for `hold`,
    /// then fade. True once they are gone.
    pub fn arrived(
        &self,
        x: &X,
        overlay: &mut Overlay,
        at: Instant,
        hold: Duration,
    ) -> Result<bool> {
        match at.elapsed().checked_sub(hold) {
            Some(since) => self.fade(x, overlay, since),
            None => Ok(false),
        }
    }
}

/// A picked scene on its way from its card.
pub struct Reveal {
    pub flight: Flight,
    /// Where the card was.
    pub from: Rectangle,
    pub target: Id,
    pub time: u32,
    pub incoming: Vec<Id>,
    /// When the window was shown under the picture. The picture stays a
    /// moment longer: apps need it to draw themselves again.
    pub shown: Option<Instant>,
}
impl Reveal {
    pub const HOLD: Duration = Duration::from_millis(150);
}

/// Scenes that left the stage on their way to their cards.
pub struct Leaving {
    pub flight: Flight,
    /// Each window with the one its card shows.
    pub cards: Vec<(Id, Id)>,
    pub landed: Option<Instant>,
}
impl Leaving {
    /// The card is moved under the picture first, without a gap.
    pub const HOLD: Duration = Duration::from_millis(40);
}

#[test]
fn flight_endpoints() {
    let rect = |x, y, width, height| Rectangle {
        x,
        y,
        width,
        height,
    };
    let (a, b) = (rect(10, 100, 2, 1), rect(-12, 0, 4, 2));
    let dimensions = |r: Rectangle| (r.x, r.y, r.width, r.height);
    assert_eq!(dimensions(frame(a, b, 0.)), dimensions(a));
    assert_eq!(dimensions(frame(a, b, 1.)), dimensions(b));
    // It starts from rest, never turns back, and is as good as there.
    assert_eq!(spring(0.), 0.);
    let steps: Vec<f32> = (0..=25).map(|i| spring(i as f32 / 100.)).collect();
    assert!(steps.is_sorted() && *steps.last().unwrap() > 0.995);
    // Around a picture: the rest of the screen, and all of it without one.
    let area = |rs: Vec<Rectangle>| {
        rs.iter()
            .map(|r| u32::from(r.width) * u32::from(r.height))
            .sum::<u32>()
    };
    let all = rect(0, 0, 100, 50);
    assert_eq!(area(around(all, rect(10, 10, 20, 20))), 100 * 50 - 20 * 20);
    assert_eq!(area(around(all, rect(-5, 40, 20, 20))), 100 * 50 - 15 * 10);
    assert_eq!(area(around(all, rect(200, 0, 5, 5))), 100 * 50);
}
