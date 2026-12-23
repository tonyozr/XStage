//! The strip of cards, the tray icon and its menu. Shadows, frames, round
//! corners and text are requests of the core protocol: the server draws
//! them, PawShell's on the GPU and antialiased.
use crate::{
    Result, accent, icon,
    picture::Picture,
    scenes::{Id, Scenes},
    shot::Canvas,
    x::{Area, Image, Preview, X},
};
use std::time::{Duration, Instant};
use std::{collections::HashMap, env};
use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::{render::PictOp, xproto::*},
    wrapper::ConnectionExt as _,
};

// The original's measures: previews within 150 x 100, 12 from the screen's
// edge, icons on their lower left corner. The rest of a card is room for
// the shadow. Only the gap is ours: 36 there, and more above low previews.
pub const WIDTH: u16 = 186;
const HEIGHT: u16 = 136;
/// Between one preview and the next. Icons reach 15 into it.
const GAP: i32 = 24;
const LEFT: i16 = 12;
const BOTTOM: i16 = 114;
/// Where previews end at most.
pub const EDGE: i16 = LEFT + 150;
const ICON_LEFT: i16 = 3;
const ICON_TOP: i16 = 99;
/// As many icons as fit side by side.
const ICONS: usize = 6;
const RADIUS: u16 = 7;
/// How near the edge the pointer brings the hidden cards out.
const REACH: i16 = 3;
/// Windows snaps what is dropped at the very edge.
const SNAP: i16 = if cfg!(windows) { 2 } else { -1 };
/// Out of sight, left of the monitor.
const AWAY: i32 = -(WIDTH as i32) - 2;
/// Out of sight wherever other monitors are.
const FAR: i32 = -20000;
const MENU: (u16, u16) = (150, 66);
/// Where the menu's second item starts.
pub const MENU_SPLIT: i16 = 33;

/// The tray icon on a 32 x 32 grid, wide like a screen: the active window
/// and two scenes beside it, as left, top, right, bottom and radius.
fn glyph() -> [(f32, f32, f32, f32, f32); 3] {
    [
        (1.5, 9., 8., 16., 2.5),
        (1.5, 18., 8., 25., 2.5),
        (10.5, 7., 30.5, 25., 4.5),
    ]
}
pub fn status(enabled: bool) -> &'static str {
    if enabled { "Enabled" } else { "Disabled" }
}
/// The size of a window's preview.
pub fn fit(width: usize, height: usize) -> (usize, usize) {
    let scale = (150. / width as f32).min(100. / height as f32);
    let size = |v: usize| ((v as f32 * scale).round() as usize).max(1);
    (size(width), size(height))
}
fn rect(x: i16, y: i16, width: u16, height: u16) -> Rectangle {
    Rectangle {
        x,
        y,
        width,
        height,
    }
}
/// The tops of previews of these heights one below the other, in the
/// middle of the screen. They move closer if it is too low for them.
fn stack(heights: &[i32], screen: i32) -> Vec<i32> {
    let gaps = (heights.len() as i32 - 1).max(1);
    let all: i32 = heights.iter().sum();
    let gap = GAP.min((screen - all) / gaps);
    let mut top = (screen - all - gap * (heights.len() as i32 - 1)) / 2;
    let place = |h: &i32| {
        let at = top;
        top += h + gap;
        at
    };
    heights.iter().map(place).collect()
}
/// A preview's place within its card.
fn spot(preview: Option<&Preview>) -> Rectangle {
    let (w, h) = preview.map_or((150, 100), |p| p.size);
    rect(LEFT, BOTTOM - h as i16, w, h)
}
/// A rectangle with round corners as rows, equal ones joined.
fn rounded(r: Rectangle, radius: u16) -> Vec<Rectangle> {
    let n = radius.min(r.width / 2).min(r.height / 2);
    let mut out = vec![];
    for i in 0..n {
        let up = f32::from(n - i) - 0.5;
        let cut = f32::from(n) - (f32::from(n).powi(2) - up * up).sqrt();
        // Only whole pixels: the frame drawn over the edge smooths the rest.
        let cut = cut.ceil() as u16;
        let (x, width) = (r.x + cut as i16, r.width - 2 * cut);
        out.push(rect(x, r.y + i as i16, width, 1));
        out.push(rect(x, r.y + (r.height - 1 - i) as i16, width, 1));
    }
    out.push(rect(r.x, r.y + n as i16, r.width, r.height - 2 * n));
    out
}
/// Where a picture is at least half opaque, row by row.
fn outline(p: &Picture, x: i16, y: i16) -> Vec<Rectangle> {
    let mut out = vec![];
    for (row, line) in p.pixels.chunks_exact(p.width).enumerate() {
        let mut col = 0;
        for run in line.chunk_by(|a, b| (a >> 31) == (b >> 31)) {
            if run[0] >> 31 != 0 {
                let (x, y) = (x + col as i16, y + row as i16);
                out.push(rect(x, y, run.len() as u16, 1));
            }
            col += run.len();
        }
    }
    out
}

struct Motion {
    w: Id,
    left: i32,
    top: i32,
    target: i32,
}
pub struct Card {
    pub w: Id,
    pub id: Id,
    name: String,
    pub group: Vec<Id>,
}
pub struct Drag {
    pub id: Id,
    pub x: i16,
    pub y: i16,
}
impl Drag {
    pub fn moved(&self, x: i16, y: i16) -> bool {
        self.x.abs_diff(x).max(self.y.abs_diff(y)) > 6
    }
}
/// Where a window dragged over the strip would go.
#[derive(Clone, Copy, PartialEq)]
pub enum Drop {
    /// To the scene of the card that shows this window.
    Onto(Id),
    /// To a scene of its own.
    Beside,
}
pub struct Ui {
    pub bounds: HashMap<Id, Rectangle>,
    pub overlap: bool,
    /// The monitor the cards were laid out on.
    area: Area,
    hidden: bool,
    hover: Option<Id>,
    /// The frame of the card under the pointer.
    accent: u32,
    pub moving: bool,
    next_pointer: Instant,
    hold: Instant,
    pub icon: Id,
    owner: Id,
    /// For cards and the menu, and their depth.
    fine: Gcontext,
    depth: u8,
    font: Font,
    pub menu: Id,
    pub menu_open: bool,
    pub cards: Vec<Card>,
    icons: HashMap<Id, Option<Picture>>,
    motion: Vec<Motion>,
    since: Instant,
    /// Their cards stay away until their pictures have flown there.
    pub awaited: Vec<Id>,
    pub images: HashMap<Id, Preview>,
    pub drag: Option<Drag>,
    /// Where the pointer has a window the user drags by its title.
    pub carried: Option<(i16, i16)>,
    /// It has been beside the strip: getting there is meant, not a window
    /// moved a little that was there all along.
    pub outside: bool,
    /// And where that would go.
    pub drop: Option<Drop>,
    pub enabled: bool,
}
impl Ui {
    pub fn new(x: &X, enabled: bool) -> Result<Self> {
        let font = x.c.generate_id()?;
        // PawShell's server has the system's own font under the first name.
        let names: [&[u8]; 3] = [
            b"-*-helvetica-medium-r-normal--13-*-*-*-*-*-iso10646-1",
            b"-misc-fixed-medium-r-normal--13-120-75-75-c-70-iso10646-1",
            b"fixed",
        ];
        for name in names {
            if x.c.open_font(font, name)?.check().is_ok() {
                break;
            }
        }
        let mut ui = Self {
            bounds: HashMap::new(),
            overlap: false,
            area: Area::default(),
            hidden: false,
            hover: None,
            accent: x.accent().unwrap_or(accent::DEFAULT),
            moving: false,
            next_pointer: Instant::now(),
            hold: Instant::now(),
            icon: 0,
            owner: 0,
            fine: 0,
            depth: 0,
            font,
            menu: 0,
            menu_open: false,
            cards: vec![],
            icons: HashMap::new(),
            motion: vec![],
            since: Instant::now(),
            awaited: vec![],
            images: HashMap::new(),
            drag: None,
            carried: None,
            outside: false,
            drop: None,
            enabled,
        };
        ui.rebuild(x)?;
        Ok(ui)
    }
    /// Takes a new accent colour over when it has changed.
    pub fn follow_accent(&mut self, x: &X) -> Result<()> {
        let accent = x.accent().unwrap_or(accent::DEFAULT);
        if std::mem::replace(&mut self.accent, accent) != accent {
            if let Some(w) = self.hover {
                self.paint(x, w)?;
            }
            if self.icon != 0 {
                self.paint_icon(x)?;
            }
        }
        Ok(())
    }
    /// Makes the windows and the GC that depend on whether 32-bit windows
    /// are see-through. Cards come back with the next layout.
    pub fn rebuild(&mut self, x: &X) -> Result<()> {
        for card in self.cards.drain(..) {
            x.c.destroy_window(card.w)?;
        }
        self.motion.clear();
        self.drag = None;
        self.hover = None;
        self.area = Area::default();
        self.menu_open = false;
        // The tray icon's depth follows the cards'.
        if self.icon != 0 {
            x.c.destroy_window(self.icon)?;
            self.icon = 0;
        }
        if self.menu != 0 {
            x.c.destroy_window(self.menu)?;
            x.c.free_gc(self.fine)?;
        }
        self.menu = x.card(MENU.0, MENU.1)?;
        x.identify(self.menu, "XStage menu")?;
        self.depth = x.depth();
        // A GC is for drawables of one depth.
        let sample = x.c.generate_id()?;
        x.c.create_pixmap(self.depth, sample, x.root, 1, 1)?;
        self.fine = x.c.generate_id()?;
        x.c.create_gc(
            self.fine,
            sample,
            &CreateGCAux::new()
                .font(self.font)
                .graphics_exposures(0)
                .join_style(JoinStyle::ROUND),
        )?;
        x.c.free_pixmap(sample)?;
        Ok(())
    }
    pub fn dock(&mut self, x: &X) -> Result<()> {
        let owner = x.owner(x.tray)?;
        if owner == self.owner && (self.icon != 0 || owner == 0) {
            return Ok(());
        }
        if self.icon != 0 {
            x.c.destroy_window(self.icon)?;
            self.icon = 0;
        }
        self.owner = owner;
        if owner == 0 {
            return Ok(());
        }
        let icon = x.tray_icon(32)?;
        self.icon = icon;
        x.identify(icon, status(self.enabled))?;
        let mut command = env::current_exe()?.to_string_lossy().as_bytes().to_vec();
        command.push(0);
        x.c.change_property8(
            PropMode::REPLACE,
            icon,
            AtomEnum::WM_COMMAND,
            AtomEnum::STRING,
            &command,
        )?;
        x.c.change_property32(
            PropMode::REPLACE,
            icon,
            x.a._XEMBED_INFO,
            x.a._XEMBED_INFO,
            &[0, 1],
        )?;
        self.paint_icon(x)?;
        x.send(
            owner,
            owner,
            x.a._NET_SYSTEM_TRAY_OPCODE,
            [0, 0, icon, 0, 0],
        )
    }
    pub fn update(&mut self, x: &X, enabled: bool) -> Result<()> {
        self.enabled = enabled;
        if self.icon != 0 {
            x.title(self.icon, status(enabled))?;
            self.paint_icon(x)?;
        }
        Ok(())
    }
    fn paint_icon(&self, x: &X) -> Result<()> {
        let w = self.icon;
        let g = x.c.get_geometry(w)?.reply()?;
        let (width, height) = (usize::from(g.width), usize::from(g.height));
        let color = if self.enabled { self.accent } else { 0x656972 };
        if self.depth != 32 {
            // No alpha to smooth the edges with.
            x.c.clear_area(false, w, 0, 0, 0, 0)?;
            x.c.change_gc(self.fine, &ChangeGCAux::new().foreground(color))?;
            let scale = |v: f32, n: usize| (v * n as f32 / 32.) as i16;
            for (l, t, r, b, radius) in glyph() {
                let area = rect(
                    scale(l, width),
                    scale(t, height),
                    scale(r - l, width) as u16,
                    scale(b - t, height) as u16,
                );
                let radius = scale(radius, width) as u16;
                x.c.poly_fill_rectangle(w, self.fine, &rounded(area, radius))?;
            }
            return Ok(());
        }
        // Straight coverage of 4 x 4 samples per pixel, premultiplied.
        let mut data = Vec::with_capacity(width * height * 4);
        for py in 0..height {
            for px in 0..width {
                let mut hits = 0;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let u = (px as f32 + (sx as f32 + 0.5) / 4.) * 32. / width as f32;
                        let v = (py as f32 + (sy as f32 + 0.5) / 4.) * 32. / height as f32;
                        hits += glyph().iter().any(|&(l, t, r, b, radius)| {
                            let (cx, cy) = ((l + r) / 2., (t + b) / 2.);
                            let dx = (u - cx).abs() - ((r - l) / 2. - radius);
                            let dy = (v - cy).abs() - ((b - t) / 2. - radius);
                            dx.max(0.).hypot(dy.max(0.)) <= radius
                        }) as u32;
                    }
                }
                let part = |shift: u32| ((color >> shift & 255) * hits / 16) << shift;
                let alpha = (255 * hits / 16) << 24;
                let pixel = alpha | part(16) | part(8) | part(0);
                data.extend(if x.c.setup().image_byte_order == ImageOrder::LSB_FIRST {
                    pixel.to_le_bytes()
                } else {
                    pixel.to_be_bytes()
                });
            }
        }
        x.c.put_image(
            ImageFormat::Z_PIXMAP,
            w,
            self.fine,
            g.width,
            g.height,
            0,
            0,
            0,
            32,
            &data,
        )?;
        Ok(())
    }
    pub fn popup(&mut self, x: &X) -> Result<()> {
        if self.menu_open {
            return self.close_menu(x);
        }
        let ptr = x.c.query_pointer(x.root)?.reply()?;
        let screen = x.c.get_geometry(x.root)?.reply()?;
        let left = i32::from(ptr.root_x)
            .min(i32::from(screen.width) - i32::from(MENU.0))
            .max(0);
        let top = i32::from(ptr.root_y)
            .min(i32::from(screen.height) - i32::from(MENU.1))
            .max(0);
        x.c.configure_window(
            self.menu,
            &ConfigureWindowAux::new()
                .x(left)
                .y(top)
                .stack_mode(StackMode::ABOVE),
        )?;
        self.menu_open = true;
        x.c.map_window(self.menu)?;
        self.paint(x, self.menu)
    }
    pub fn close_menu(&mut self, x: &X) -> Result<()> {
        self.menu_open = false;
        x.c.unmap_window(self.menu)?;
        Ok(())
    }

    pub fn layout(&mut self, x: &X, s: &Scenes, flights: &[Id]) -> Result<()> {
        let cards = s.cards();
        if self.area == x.area
            && self
                .cards
                .iter()
                .map(|c| (c.id, &c.name, &c.group))
                .eq(cards.iter().map(|(id, name, group)| (*id, name, group)))
        {
            return Ok(());
        }
        if cards.is_empty() {
            self.hidden = false;
            self.hover = None;
            self.hold = Instant::now();
        }
        self.area = x.area;
        // A card that goes leaves its window to one that comes: opening a
        // window holds up PawShell's server in the middle of a reveal.
        let (mut old, mut spare): (Vec<_>, Vec<_>) = std::mem::take(&mut self.cards)
            .into_iter()
            .partition(|old| cards.iter().any(|c| c.0 == old.id));
        self.icons
            .retain(|id, _| cards.iter().any(|c| c.2.contains(id)));
        self.motion.clear();
        let heights: Vec<i32> = (cards.iter())
            .map(|c| spot(self.images.get(&c.0)).height.into())
            .collect();
        let tops = stack(&heights, x.area.height.into());
        for (i, (id, name, group)) in cards.into_iter().enumerate() {
            let target = i32::from(x.area.y) + tops[i] + heights[i] - i32::from(BOTTOM);
            for &id in group.iter().take(ICONS) {
                self.icons.entry(id).or_insert_with(|| icon::load(x, id));
            }
            if flights.contains(&id) {
                self.hold = Instant::now() + Duration::from_millis(390);
                self.hidden = false;
            }
            let (w, left, top) = if let Some(index) = old.iter().position(|c| c.id == id) {
                let w = old.swap_remove(index).w;
                let g = x.c.get_geometry(w)?.reply()?;
                (w, i32::from(g.x), i32::from(g.y))
            } else {
                let w = match spare.pop() {
                    Some(card) => card.w,
                    None => {
                        let w = x.card(WIDTH, HEIGHT)?;
                        x.identify(w, "XStage")?;
                        w
                    }
                };
                let left = i32::from(x.area.x) + AWAY;
                let place = ConfigureWindowAux::new().x(Self::seen(x, left)).y(target);
                x.c.configure_window(w, &place)?;
                (w, left, target)
            };
            self.cards.push(Card { w, id, name, group });
            self.motion.push(Motion {
                w,
                left,
                top,
                target,
            });
            x.c.map_window(w)?;
            self.paint(x, w)?;
        }
        for card in spare {
            x.c.destroy_window(card.w)?;
        }
        self.since = Instant::now();
        self.moving = true;
        Ok(())
    }

    /// Where a card's preview comes to rest on the screen.
    pub fn slot(&self, id: Id) -> Option<Rectangle> {
        let card = self.cards.iter().find(|c| c.id == id)?;
        let motion = self.motion.iter().find(|m| m.w == card.w)?;
        let mut r = spot(self.images.get(&id));
        r.x += self.area.x;
        r.y += motion.target as i16;
        Some(r)
    }
    /// Puts the awaited cards in their places at once.
    pub fn land(&mut self, x: &X) -> Result<()> {
        for id in std::mem::take(&mut self.awaited) {
            if let Some(card) = self.cards.iter().find(|c| c.id == id)
                && let Some(m) = self.motion.iter_mut().find(|m| m.w == card.w)
            {
                (m.left, m.top) = (self.area.x.into(), m.target);
                let place = ConfigureWindowAux::new().x(m.left).y(m.target);
                x.c.configure_window(m.w, &place)?;
            }
        }
        Ok(())
    }
    /// Lets all cards go to their places from where they are.
    pub fn settle(&mut self, x: &X) -> Result<()> {
        for m in &mut self.motion {
            let g = x.c.get_geometry(m.w)?.reply()?;
            (m.left, m.top) = (g.x.into(), g.y.into());
        }
        self.since = Instant::now();
        self.moving = true;
        Ok(())
    }

    /// Whether another monitor is left of this one: cards on their way out
    /// would be seen there, so they just come and go.
    fn walled(x: &X) -> bool {
        let a = x.area;
        let beside = |m: &Area| {
            let ends = |r: &Area| i32::from(r.y) + i32::from(r.height);
            m.x < a.x && i32::from(m.y) < ends(&a) && i32::from(a.y) < ends(m)
        };
        x.monitors.iter().any(beside)
    }
    /// Where a card is put for a place that may be left of the monitor.
    fn seen(x: &X, left: i32) -> i32 {
        if left < x.area.x.into() && Self::walled(x) {
            FAR
        } else {
            left
        }
    }
    /// A point as seen from the monitor's left edge; far from it on others.
    pub fn local(&self, (x, y): (i16, i16)) -> (i16, i16) {
        let a = self.area;
        let inside = |v: i16, start: i16, length: u16| {
            (0..i32::from(length)).contains(&(i32::from(v) - i32::from(start)))
        };
        if inside(x, a.x, a.width) && inside(y, a.y, a.height) {
            (x - a.x, y)
        } else {
            (i16::MAX, y)
        }
    }

    /// What a window dropped at this point goes to, if it is the strip's.
    pub fn drop_at(&self, at: (i16, i16)) -> Option<Drop> {
        let (x, y) = self.local(at);
        if self.hidden || x <= SNAP || x > WIDTH as i16 {
            return None;
        }
        let half = GAP as i16 / 2;
        let under = self.cards.iter().find(|c| {
            self.slot(c.id)
                .is_some_and(|r| (r.y - half..r.y + r.height as i16 + half).contains(&y))
        });
        Some(under.map_or(Drop::Beside, |c| Drop::Onto(c.id)))
    }
    /// The strip while a window is dragged: it stays as it is, comes out for
    /// one that is brought there, and frames the card below.
    fn guide(&mut self, x: &X, at: (i16, i16)) -> Result<()> {
        let left = self.local(at).0;
        self.outside |= left > WIDTH as i16;
        let near = if self.outside { WIDTH as i16 } else { REACH };
        let out = self.hidden && left <= near;
        self.hidden &= !out;
        let drop = self.drop_at(at);
        let entered = drop.is_some() && self.drop.is_none();
        self.drop = drop;
        if out || entered {
            self.raise(x)?;
        }
        let hover = match drop {
            Some(Drop::Onto(id)) => self.cards.iter().find(|c| c.id == id).map(|c| c.w),
            _ => None,
        };
        self.point(x, hover)?;
        if out { self.settle(x) } else { Ok(()) }
    }
    /// Frames the card under the pointer.
    fn point(&mut self, x: &X, hover: Option<Id>) -> Result<()> {
        let previous = std::mem::replace(&mut self.hover, hover);
        if previous != hover {
            for w in [previous, hover].into_iter().flatten() {
                self.paint(x, w)?;
            }
        }
        Ok(())
    }
    /// Puts the cards over all windows.
    fn raise(&self, x: &X) -> Result<()> {
        let above = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
        for m in &self.motion {
            x.c.configure_window(m.w, &above)?;
        }
        Ok(())
    }

    pub fn pointer(&mut self, x: &X, now: Instant) -> Result<()> {
        if let Some(drag) = &self.drag {
            let p = x.c.query_pointer(x.root)?.reply()?;
            if drag.moved(p.root_x, p.root_y)
                && let Some(card) = self.cards.iter().find(|c| c.id == drag.id)
                && let Some(m) = self.motion.iter().find(|m| m.w == card.w)
            {
                self.moving = false;
                let place = ConfigureWindowAux::new()
                    .x(i32::from(self.area.x) + i32::from(p.root_x) - i32::from(drag.x))
                    .y(m.target + i32::from(p.root_y) - i32::from(drag.y))
                    .stack_mode(StackMode::ABOVE);
                x.c.configure_window(card.w, &place)?;
            }
            return Ok(());
        }
        if let Some(at) = self.carried {
            return self.guide(x, at);
        }
        (self.drop, self.outside) = (None, false);
        if self.cards.is_empty() || !self.awaited.is_empty() || now < self.next_pointer {
            return Ok(());
        }
        self.next_pointer = now + Duration::from_millis(30);
        let p = x.c.query_pointer(x.root)?.reply()?;
        let hover = self.cards.iter().find(|c| c.w == p.child).map(|c| c.w);
        let left = self.local((p.root_x, p.root_y)).0;
        let inside = left <= WIDTH as i16;
        if inside && !self.hidden {
            self.hold = self.hold.max(now + Duration::from_millis(150));
        }
        let hidden = self.overlap
            && now >= self.hold
            && left > if self.hidden { REACH } else { WIDTH as i16 };
        if hidden == self.hidden && hover == self.hover {
            return Ok(());
        }
        self.hidden = hidden;
        self.point(x, hover)?;
        if !hidden {
            self.raise(x)?;
        }
        self.settle(x)
    }

    pub fn animate(&mut self, x: &X, now: Instant) -> Result<()> {
        if !self.moving {
            return Ok(());
        }
        let elapsed = now.saturating_duration_since(self.since).as_secs_f32();
        self.moving = false;
        let walled = Self::walled(x);
        let awaited = self.cards.iter().filter(|c| self.awaited.contains(&c.id));
        let awaited: Vec<Id> = awaited.map(|c| c.w).collect();
        for (i, m) in self.motion.iter().enumerate() {
            if awaited.contains(&m.w) {
                self.moving = true;
                continue;
            }
            let dest = i32::from(self.area.x) + if self.hidden { AWAY } else { 0 };
            let distance = (dest - m.left).abs();
            let delay = if distance > 100 { i as f32 * 0.009 } else { 0. };
            let mut t = ((elapsed - delay) / 0.17).clamp(0., 1.);
            if walled && dest != m.left {
                t = 1.;
            }
            let ease = 1. - (1. - t).powi(3);
            let lerp = |a: i32, b: i32| a + ((b - a) as f32 * ease).round() as i32;
            x.c.configure_window(
                m.w,
                &ConfigureWindowAux::new()
                    .x(Self::seen(x, lerp(m.left, dest)))
                    .y(lerp(m.top, m.target)),
            )?;
            self.moving |= t < 1.;
        }
        Ok(())
    }

    pub fn paint(&self, x: &X, w: Id) -> Result<()> {
        if w == self.icon {
            return self.paint_icon(x);
        }
        let card = self.cards.iter().find(|c| c.w == w);
        let (width, height) = match card {
            Some(_) => (WIDTH, HEIGHT),
            None if w == self.menu => MENU,
            None => return Ok(()),
        };
        // Composed off the screen so a change never flashes an empty frame.
        let pix = x.c.generate_id()?;
        x.c.create_pixmap(self.depth, pix, x.root, width, height)?;
        self.pen(x, 0, 0)?;
        x.c.poly_fill_rectangle(pix, self.fine, &[rect(0, 0, width, height)])?;
        let area = match card {
            Some(card) => self.draw_card(x, pix, card)?,
            None => self.draw_menu(x, pix)?,
        };
        self.shape(x, w, &area)?;
        // PawShell's server lays a copy with alpha over what is there.
        x.c.clear_area(false, w, 0, 0, 0, 0)?;
        x.c.copy_area(pix, w, self.fine, 0, 0, 0, 0, width, height)?;
        x.c.free_pixmap(pix)?;
        Ok(())
    }
    /// See-through windows only take clicks where something is. Without a
    /// compositor the window itself gets that outline.
    fn shape(&self, x: &X, w: Id, area: &[Rectangle]) -> Result<()> {
        use x11rb::protocol::shape::{self, ConnectionExt as _, SK, SO};
        if x.c
            .extension_information(shape::X11_EXTENSION_NAME)?
            .is_none()
        {
            return Ok(());
        }
        let kind = if self.depth == 32 {
            SK::INPUT
        } else {
            SK::BOUNDING
        };
        x.c.shape_rectangles(SO::SET, kind, ClipOrdering::UNSORTED, w, 0, 0, area)?;
        Ok(())
    }

    fn draw_menu(&self, x: &X, w: Id) -> Result<Vec<Rectangle>> {
        let all = rect(0, 0, MENU.0, MENU.1);
        self.plate(x, w, all, RADIUS, 0xff1b202c)?;
        self.frame(x, w, all, RADIUS, 0xff465269, 1)?;
        let action = if self.enabled { "Disable" } else { "Enable" };
        self.label(x, w, 14, 22, action, false)?;
        self.pen(x, 0xff343d4f, 0)?;
        let line = rect(10, MENU_SPLIT - 1, MENU.0 - 20, 1);
        x.c.poly_fill_rectangle(w, self.fine, &[line])?;
        self.label(x, w, 14, 53, "Quit XStage", false)?;
        Ok(rounded(all, RADIUS))
    }
    /// Draws a card and tells its outline.
    fn draw_card(&self, x: &X, w: Id, card: &Card) -> Result<Vec<Rectangle>> {
        let preview = self.images.get(&card.id);
        let r = spot(preview);
        let radius = RADIUS.min(r.width / 2).min(r.height / 2);
        let mut area = rounded(r, radius);
        if self.depth == 32 {
            let below = rect(r.x + 1, r.y + 3, r.width - 1, r.height - 1);
            self.shadow(x, w, below, 16, 0.5)?;
        }
        match preview {
            Some(p) => {
                let shot = match &p.image {
                    Image::Whole(shot) => Some(&**shot),
                    Image::Small(shot) => Some(shot),
                    Image::Pixels(p) => {
                        self.picture(x, w, p, (r.x, r.y), Some(&area))?;
                        None
                    }
                };
                if let Some(shot) = shot
                    && let Some(canvas) = Canvas::new(x, w, self.depth)?
                {
                    canvas.clip(&area)?;
                    shot.draw(x, &canvas, PictOp::OVER, r, r, 1.)?;
                }
            }
            None => self.plate(x, w, r, radius, 0xff293449)?,
        }
        // Also covers the steps the clip leaves at the corners.
        let (edge, pen) = if self.hover == Some(card.w) {
            (0xff00_0000 | self.accent, 2)
        } else {
            (0xff59616f, 1)
        };
        self.frame(x, w, r, radius, edge, pen)?;
        let size = icon::SIZE as i16;
        for (i, id) in card.group.iter().take(ICONS).enumerate() {
            let left = ICON_LEFT + i as i16 * size;
            let Some(Some(p)) = self.icons.get(id) else {
                area.extend(self.monogram(x, w, left, &card.name)?);
                continue;
            };
            let solid = outline(p, left, ICON_TOP);
            if x.paw {
                let inner = size as u16 - 18;
                let core = rect(left + 9, ICON_TOP + 11, inner, inner);
                self.shadow(x, w, core, 11, 0.45)?;
                self.picture(x, w, p, (left, ICON_TOP), None)?;
            } else {
                // Core X would leave holes in the preview instead.
                self.picture(x, w, p, (left, ICON_TOP), Some(&solid))?;
            }
            area.extend(solid);
        }
        Ok(area)
    }
    /// A stable sign for applications with no usable icon.
    fn monogram(&self, x: &X, w: Id, left: i16, name: &str) -> Result<Vec<Rectangle>> {
        let palette = [0x3366a3, 0x29796f, 0x8553a6, 0xa84c63, 0x986229, 0x4855b5];
        let key = name
            .bytes()
            .fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
        let size = icon::SIZE as u16 - 2;
        let r = rect(left + 1, ICON_TOP + 1, size, size);
        self.plate(x, w, r, 8, 0xff00_0000 | palette[key % palette.len()])?;
        let initial: String = name.chars().next().unwrap_or('?').to_uppercase().collect();
        self.label(x, w, r.x + 14, r.y + 19, &initial, true)?;
        Ok(rounded(r, 8))
    }

    fn pen(&self, x: &X, color: u32, width: u32) -> Result<()> {
        let values = ChangeGCAux::new().foreground(color).line_width(width);
        x.c.change_gc(self.fine, &values)?;
        Ok(())
    }
    /// Text on its baseline, over what is there.
    fn label(&self, x: &X, w: Id, left: i16, y: i16, s: &str, centered: bool) -> Result<()> {
        let chars: Vec<Char2b> = s
            .chars()
            .take(100)
            .map(|c| {
                let [byte1, byte2] = u16::try_from(c as u32).unwrap_or(63).to_be_bytes();
                Char2b { byte1, byte2 }
            })
            .collect();
        let mut left = left;
        if centered {
            let size = x.c.query_text_extents(self.font, &chars)?.reply()?;
            left -= (size.overall_width / 2) as i16;
        }
        self.pen(x, 0xfff1f5ff, 0)?;
        let mut item = vec![chars.len() as u8, 0];
        item.extend(chars.iter().flat_map(|c| [c.byte1, c.byte2]));
        x.c.poly_text16(w, self.fine, left, y, &item)?;
        Ok(())
    }
    /// A filled rectangle with round corners. Opaque colours only: its
    /// parts overlap.
    fn plate(&self, x: &X, w: Id, r: Rectangle, radius: u16, color: u32) -> Result<()> {
        self.pen(x, color, 0)?;
        let d = radius * 2;
        let (right, low) = (r.x + (r.width - d) as i16, r.y + (r.height - d) as i16);
        let corners = [(r.x, r.y), (right, r.y), (r.x, low), (right, low)].map(|(x, y)| Arc {
            x,
            y,
            width: d,
            height: d,
            angle1: 0,
            angle2: 360 * 64,
        });
        x.c.poly_fill_arc(w, self.fine, &corners)?;
        let n = radius as i16;
        let parts = [
            rect(r.x + n, r.y, r.width - d, r.height),
            rect(r.x, r.y + n, r.width, r.height - d),
        ];
        x.c.poly_fill_rectangle(w, self.fine, &parts)?;
        Ok(())
    }
    /// The outline of the same.
    fn frame(&self, x: &X, w: Id, r: Rectangle, radius: u16, color: u32, pen: u32) -> Result<()> {
        self.pen(x, color, pen)?;
        let (d, n) = (radius * 2, radius as i16);
        let (right, low) = (r.x + r.width as i16 - 1, r.y + r.height as i16 - 1);
        let e = d as i16;
        let corners = [
            (right - e, r.y),
            (r.x, r.y),
            (r.x, low - e),
            (right - e, low - e),
        ];
        let mut quarter = 0;
        let arcs = corners.map(|(x, y)| {
            quarter += 90 * 64;
            Arc {
                x,
                y,
                width: d,
                height: d,
                angle1: quarter - 90 * 64,
                angle2: 90 * 64,
            }
        });
        x.c.poly_arc(w, self.fine, &arcs)?;
        let line = |x1, y1, x2, y2| Segment { x1, y1, x2, y2 };
        let lines = [
            line(r.x + n, r.y, right - n, r.y),
            line(r.x + n, low, right - n, low),
            line(r.x, r.y + n, r.x, low - n),
            line(right, r.y + n, right, low - n),
        ];
        x.c.poly_segment(w, self.fine, &lines)?;
        Ok(())
    }
    /// A soft shadow: ever narrower pens with round joins around `r`, each
    /// a little darker.
    fn shadow(&self, x: &X, w: Id, r: Rectangle, spread: u32, dark: f32) -> Result<()> {
        let mut before = 0.;
        for d in (1..=spread).rev() {
            let t = 1. - d as f32 / (spread + 1) as f32;
            let now = dark * t * t;
            // PawShell's server lays a colour over what is there, core X
            // puts it in its place.
            let alpha = if x.paw {
                1. - (1. - now) / (1. - before)
            } else {
                now
            };
            before = now;
            self.pen(x, ((alpha * 255.).round() as u32) << 24, d * 2)?;
            x.c.poly_rectangle(w, self.fine, &[r])?;
        }
        Ok(())
    }
    /// A window's picture or an icon, through a clip.
    fn picture(
        &self,
        x: &X,
        w: Id,
        p: &Picture,
        (left, top): (i16, i16),
        clip: Option<&[Rectangle]>,
    ) -> Result<()> {
        if let Some(clip) = clip {
            x.c.set_clip_rectangles(ClipOrdering::UNSORTED, self.fine, 0, 0, clip)?;
        }
        x.c.put_image(
            ImageFormat::Z_PIXMAP,
            w,
            self.fine,
            p.width as u16,
            p.height as u16,
            left,
            top,
            0,
            self.depth,
            &p.bytes(),
        )?;
        if clip.is_some() {
            let none = ChangeGCAux::new().clip_mask(x11rb::NONE);
            x.c.change_gc(self.fine, &none)?;
        }
        Ok(())
    }
}

#[test]
fn previews_fit_and_round() {
    assert_eq!(fit(1500, 1000), (150, 100));
    assert_eq!(fit(5120, 1440), (150, 42));
    assert_eq!(fit(100, 4000), (3, 100));
    assert_eq!(stack(&[100, 42, 80], 1000), [365, 489, 555]);
    assert_eq!(stack(&[100, 100], 190), [0, 90]);
    assert!(stack(&[], 1000).is_empty());
    let rows = rounded(rect(5, 5, 40, 30), 7);
    assert_eq!(rows.iter().map(|r| r.height).sum::<u16>(), 30);
    assert!(rows[0].width < 40 && rows.last().unwrap().width == 40);
}
