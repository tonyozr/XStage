use crate::{
    Result,
    scenes::{Id, Scenes},
    x::{Preview, X},
};
use std::time::{Duration, Instant};
use std::{collections::HashMap, env};
use x11rb::{connection::Connection, protocol::xproto::*, wrapper::ConnectionExt as _};

pub const WIDTH: u16 = 174;
const HEIGHT: u16 = 116;
pub fn status(enabled: bool) -> &'static str {
    if enabled { "Enabled" } else { "Disabled" }
}
struct Motion {
    w: Id,
    left: i32,
    top: i32,
    target: i32,
    fly: bool,
}
pub struct Ui {
    pub bounds: HashMap<Id, Rectangle>,
    pub overlap: bool,
    height: i32,
    hidden: bool,
    hover: Option<Id>,
    moving: bool,
    next_pointer: Instant,
    hold: Instant,
    pub icon: Id,
    owner: Id,
    pub(crate) gc: Gcontext,
    pub menu: Id,
    pub menu_open: bool,
    pub cards: Vec<(Id, Id, String)>,
    icons: HashMap<Id, Vec<u8>>,
    motion: Vec<Motion>,
    since: Instant,
    pub images: HashMap<Id, Preview>,
    pub drag: Option<(Id, i16, i16)>,
    pub enabled: bool,
}
impl Ui {
    pub fn new(x: &X, enabled: bool) -> Result<Self> {
        let gc = x.c.generate_id()?;
        let font = x.c.generate_id()?;
        if x.c
            .open_font(
                font,
                b"-misc-fixed-medium-r-normal--13-120-75-75-c-70-iso10646-1",
            )?
            .check()
            .is_err()
        {
            x.c.open_font(font, b"fixed")?;
        }
        x.c.create_gc(
            gc,
            x.root,
            &CreateGCAux::new().font(font).background(0x171b26),
        )?;
        let menu = x.window(140, 58, true)?;
        x.identify(menu, "XStage menu")?;
        Ok(Self {
            bounds: HashMap::new(),
            overlap: false,
            height: 0,
            hidden: false,
            hover: None,
            moving: false,
            next_pointer: Instant::now(),
            hold: Instant::now(),
            icon: 0,
            owner: 0,
            gc,
            menu,
            menu_open: false,
            cards: vec![],
            icons: HashMap::new(),
            motion: vec![],
            since: Instant::now(),
            images: HashMap::new(),
            drag: None,
            enabled,
        })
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
        let icon = x.window(32, 32, false)?;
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
    fn rect(&self, x: &X, w: Id, r: (i16, i16, u16, u16), color: u32) -> Result<()> {
        x.c.change_gc(self.gc, &ChangeGCAux::new().foreground(color))?;
        x.c.poly_fill_rectangle(
            w,
            self.gc,
            &[Rectangle {
                x: r.0,
                y: r.1,
                width: r.2,
                height: r.3,
            }],
        )?;
        Ok(())
    }
    fn label(&self, x: &X, w: Id, left: i16, y: i16, s: &str) -> Result<()> {
        x.c.change_gc(self.gc, &ChangeGCAux::new().foreground(0xf1f5ff))?;
        let limit = if left > 10 { 18 } else { 22 };
        let mut text = s.chars().take(limit + 1).collect::<Vec<_>>();
        if text.len() > limit {
            text.truncate(limit - 3);
            text.extend(['.'; 3]);
        }
        let chars = text
            .into_iter()
            .map(|c| {
                let [byte1, byte2] = u16::try_from(c as u32).unwrap_or(63).to_be_bytes();
                Char2b { byte1, byte2 }
            })
            .collect::<Vec<_>>();
        x.c.image_text16(w, self.gc, left, y, &chars)?;
        Ok(())
    }
    fn paint_icon(&self, x: &X) -> Result<()> {
        let w = self.icon;
        let g = x.c.get_geometry(w)?.reply()?;
        self.rect(x, w, (0, 0, g.width, g.height), 0x171b26)?;
        let size = g.width.min(g.height);
        let unit = |v: u16| ((v as u32 * size as u32 / 32) as u16).max(1);
        let color = if self.enabled { 0x76ceff } else { 0x656972 };
        for top in [5, 13, 21] {
            self.rect(
                x,
                w,
                (unit(3) as i16, unit(top) as i16, unit(6), unit(6)),
                color,
            )?;
        }
        self.rect(
            x,
            w,
            (unit(12) as i16, unit(5) as i16, unit(17), unit(22)),
            color,
        )?;
        self.rect(
            x,
            w,
            (unit(14) as i16, unit(10) as i16, unit(13), unit(15)),
            0x252c3e,
        )
    }
    pub fn popup(&mut self, x: &X) -> Result<()> {
        if self.menu_open {
            return self.close_menu(x);
        }
        let ptr = x.c.query_pointer(x.root)?.reply()?;
        let screen = x.c.get_geometry(x.root)?.reply()?;
        let left = i32::from(ptr.root_x)
            .min(i32::from(screen.width) - 140)
            .max(0);
        let top = i32::from(ptr.root_y)
            .min(i32::from(screen.height) - 58)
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
        let h = i32::from(x.c.get_geometry(x.root)?.reply()?.height);
        if self.height == h
            && self
                .cards
                .iter()
                .map(|(_, id, name)| (*id, name))
                .eq(cards.iter().map(|(id, name)| (*id, name)))
        {
            return Ok(());
        }
        if cards.is_empty() {
            self.hidden = false;
            self.hover = None;
            self.hold = Instant::now();
        }
        self.height = h;
        // A card that goes leaves its window to one that comes: opening a
        // window holds up PawShell's server in the middle of a reveal.
        let (mut old, mut spare): (Vec<_>, Vec<_>) = std::mem::take(&mut self.cards)
            .into_iter()
            .partition(|(_, id, _)| cards.iter().any(|c| c.0 == *id));
        for (_, id, _) in &spare {
            self.icons.remove(id);
        }
        self.motion.clear();
        let stride = (i32::from(HEIGHT) + 12).min(h / cards.len().max(1) as i32);
        let start = (h - stride * cards.len() as i32) / 2;
        for (i, (id, name)) in cards.into_iter().enumerate() {
            let target = start + i as i32 * stride;
            let (w, left, top, fly) = if let Some(index) = old.iter().position(|c| c.1 == id) {
                let (w, _, _) = old.swap_remove(index);
                let g = x.c.get_geometry(w)?.reply()?;
                (w, i32::from(g.x), i32::from(g.y), false)
            } else {
                let w = match spare.pop() {
                    Some((w, _, _)) => w,
                    None => {
                        let w = x.window(WIDTH, HEIGHT, true)?;
                        x.identify(w, "XStage")?;
                        w
                    }
                };
                if let Some(pixels) = crate::icon::load(x, id) {
                    self.icons.insert(id, pixels);
                }
                let (left, top, fly) = if flights.contains(&id)
                    && let Some(r) = self.bounds.get(&id)
                {
                    self.hold = Instant::now() + Duration::from_millis(390);
                    self.hidden = false;
                    (
                        i32::from(r.x) + (i32::from(r.width) - i32::from(WIDTH)) / 2,
                        i32::from(r.y) + (i32::from(r.height) - i32::from(HEIGHT)) / 2,
                        true,
                    )
                } else {
                    (-i32::from(WIDTH), target, false)
                };
                x.c.configure_window(w, &ConfigureWindowAux::new().x(left).y(top))?;
                (w, left, top, fly)
            };
            self.cards.push((w, id, name));
            self.motion.push(Motion {
                w,
                left,
                top,
                target,
                fly,
            });
            x.c.map_window(w)?;
            self.paint(x, w)?;
        }
        for (w, _, _) in spare {
            x.c.destroy_window(w)?;
        }
        self.since = Instant::now();
        self.moving = true;
        Ok(())
    }

    pub fn pointer(&mut self, x: &X, now: Instant) -> Result<()> {
        if self.cards.is_empty() || self.drag.is_some() || now < self.next_pointer {
            return Ok(());
        }
        if self.moving && self.motion.iter().any(|m| m.fly) {
            return Ok(());
        }
        self.next_pointer = now + Duration::from_millis(30);
        let p = x.c.query_pointer(x.root)?.reply()?;
        let hover = self.cards.iter().find(|c| c.0 == p.child).map(|c| c.0);
        let inside = p.root_x <= WIDTH as i16 + 24;
        if inside && !self.hidden {
            self.hold = self.hold.max(now + Duration::from_millis(150));
        }
        let hidden = self.overlap
            && now >= self.hold
            && p.root_x > if self.hidden { 3 } else { WIDTH as i16 + 24 };
        if hidden == self.hidden && hover == self.hover {
            return Ok(());
        }
        let previous = self.hover;
        self.hidden = hidden;
        self.hover = hover;
        for w in [previous, hover].into_iter().flatten() {
            self.paint(x, w)?;
        }
        for m in &mut self.motion {
            let g = x.c.get_geometry(m.w)?.reply()?;
            m.left = g.x.into();
            m.top = g.y.into();
            m.fly = false;
            if !hidden {
                x.c.configure_window(m.w, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
            }
        }
        self.since = now;
        self.moving = true;
        Ok(())
    }

    pub fn animate(&mut self, x: &X, now: Instant) -> Result<()> {
        if !self.moving {
            return Ok(());
        }
        let elapsed = now.saturating_duration_since(self.since).as_secs_f32();
        self.moving = false;
        for (i, m) in self.motion.iter().enumerate() {
            let dest = if self.hidden {
                -i32::from(WIDTH) - 2
            } else if self.hover == Some(m.w) {
                20
            } else {
                10
            };
            let distance = (dest - m.left).abs();
            let duration = if m.fly {
                0.235
            } else if distance <= 10 && m.top == m.target {
                0.105
            } else {
                0.17
            };
            let delay = if distance > 100 && !m.fly {
                i as f32 * 0.009
            } else {
                0.0
            };
            let t = ((elapsed - delay) / duration).clamp(0., 1.);
            let ease = if m.fly {
                t * t * (3. - 2. * t)
            } else {
                1. - (1. - t).powi(3)
            };
            let lerp = |a: i32, b: i32| a + ((b - a) as f32 * ease).round() as i32;
            let arc = if m.fly {
                (distance as f32 * 0.15).min(76.) * 4. * ease * (1. - ease)
            } else {
                0.
            };
            x.c.configure_window(
                m.w,
                &ConfigureWindowAux::new()
                    .x(lerp(m.left, dest))
                    .y(lerp(m.top, m.target) - arc.round() as i32),
            )?;
            self.moving |= t < 1.;
        }
        Ok(())
    }
    pub fn paint(&self, x: &X, w: Id) -> Result<()> {
        if w == self.icon {
            return self.paint_icon(x);
        }
        if w == self.menu {
            self.rect(x, w, (0, 0, 140, 58), 0x171b26)?;
            self.label(
                x,
                w,
                10,
                19,
                if self.enabled { "Disable" } else { "Enable" },
            )?;
            self.rect(x, w, (8, 28, 124, 1), 0x465269)?;
            return self.label(x, w, 10, 47, "Quit XStage");
        }
        let Some((_, id, title)) = self.cards.iter().find(|c| c.0 == w) else {
            return Ok(());
        };
        // Compose offscreen so a hover change never flashes an empty frame.
        let card = w;
        let w = x.c.generate_id()?;
        x.c.create_pixmap(24, w, x.root, WIDTH, HEIGHT)?;
        let hover = self.hover == Some(card);
        let edge = if hover { 0x90e7ff } else { 0x445470 };
        self.rect(x, w, (0, 0, WIDTH, HEIGHT), 0x171b26)?;
        self.rect(x, w, (0, 0, WIDTH, 1), edge)?;
        self.rect(x, w, (WIDTH as i16 - 1, 1, 1, HEIGHT - 1), edge)?;
        self.rect(x, w, (0, HEIGHT as i16 - 1, WIDTH, 1), edge)?;
        for i in 0..16u32 {
            let top = i * u32::from(HEIGHT) / 16;
            let bottom = (i + 1) * u32::from(HEIGHT) / 16;
            let color = 0x5de4ff + i * 0x050000 - i * 0x000600;
            self.rect(
                x,
                w,
                (
                    0,
                    top as i16,
                    if hover { 4 } else { 2 },
                    (bottom - top) as u16,
                ),
                color,
            )?;
        }
        self.rect(x, w, (9, 7, 156, 84), 0x394961)?;
        self.rect(x, w, (10, 8, 154, 82), 0x293449)?;
        if let Some(p) = self.images.get(id) {
            x.c.put_image(
                ImageFormat::Z_PIXMAP,
                w,
                self.gc,
                p.width,
                p.height,
                ((WIDTH - p.width) / 2) as i16,
                (8 + (82 - p.height) / 2) as i16,
                0,
                24,
                &p.pixels,
            )?;
        }
        if let Some(pixels) = self.icons.get(id) {
            x.c.put_image(
                ImageFormat::Z_PIXMAP,
                w,
                self.gc,
                24,
                24,
                8,
                91,
                0,
                24,
                pixels,
            )?;
        } else {
            // A stable monogram for applications with no usable icon.
            let palette = [0x3366a3, 0x29796f, 0x8553a6, 0xa84c63, 0x986229, 0x4855b5];
            let key = title
                .bytes()
                .fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
            let bg = palette[key % palette.len()];
            self.rect(x, w, (9, 93, 22, 19), bg)?;
            self.rect(x, w, (11, 91, 18, 23), bg)?;
            let initial = title
                .chars()
                .next()
                .unwrap_or('?')
                .to_uppercase()
                .to_string();
            x.c.change_gc(self.gc, &ChangeGCAux::new().background(bg))?;
            self.label(x, w, 17, 107, &initial)?;
            x.c.change_gc(self.gc, &ChangeGCAux::new().background(0x171b26))?;
        }
        self.label(x, w, 39, 107, title)?;
        x.c.copy_area(w, card, self.gc, 0, 0, 0, 0, WIDTH, HEIGHT)?;
        x.c.free_pixmap(w)?;
        Ok(())
    }
}
