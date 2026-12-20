use crate::{
    Result,
    scenes::{Id, Scenes},
    x::{Preview, X},
};
use std::time::Instant;
use std::{collections::HashMap, env};
use x11rb::{connection::Connection, protocol::xproto::*, wrapper::ConnectionExt as _};

pub const WIDTH: u16 = 174;
const HEIGHT: u16 = 116;
pub fn status(enabled: bool) -> &'static str {
    if enabled { "Enabled" } else { "Disabled" }
}
pub struct Ui {
    pub icon: Id,
    owner: Id,
    gc: Gcontext,
    pub menu: Id,
    pub menu_open: bool,
    pub cards: Vec<(Id, Id, String)>,
    icons: HashMap<Id, Vec<u8>>,
    motion: Vec<(Id, i32, i32, i32)>,
    since: Instant,
    pub images: HashMap<Id, Preview>,
    pub drag: Option<(Id, i16, i16)>,
    pub enabled: bool,
}
impl Ui {
    pub fn new(x: &X, enabled: bool) -> Result<Self> {
        let gc = x.c.generate_id()?;
        let font = x.c.generate_id()?;
        x.c.open_font(font, b"fixed")?;
        x.c.create_gc(
            gc,
            x.root,
            &CreateGCAux::new().font(font).background(0x171b26),
        )?;
        let menu = x.window(140, 58, true)?;
        x.identify(menu, "XStage menu")?;
        Ok(Self {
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
        let text = s
            .chars()
            .take(if left > 10 { 20 } else { 25 })
            .map(|c| {
                if c.is_ascii_graphic() || c == ' ' {
                    c as u8
                } else {
                    b'?'
                }
            })
            .collect::<Vec<_>>();
        x.c.image_text8(w, self.gc, left, y, &text)?;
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
    pub fn layout(&mut self, x: &X, s: &Scenes) -> Result<()> {
        let cards = s.cards();
        if self
            .cards
            .iter()
            .map(|(_, id, name)| (*id, name))
            .eq(cards.iter().map(|(id, name)| (*id, name)))
        {
            return Ok(());
        }
        let mut previous = HashMap::new();
        self.motion.clear();
        self.icons.clear();
        for (window, id, _) in self.cards.drain(..) {
            let g = x.c.get_geometry(window)?.reply()?;
            previous.insert(id, (i32::from(g.x), i32::from(g.y)));
            x.c.destroy_window(window)?;
        }
        let h = i32::from(x.c.get_geometry(x.root)?.reply()?.height);
        let stride = (i32::from(HEIGHT) + 12).min(h / cards.len().max(1) as i32);
        let start = (h - stride * cards.len() as i32) / 2;
        for (i, (id, name)) in cards.into_iter().enumerate() {
            let target = start + i as i32 * stride;
            let (left, top) = previous
                .get(&id)
                .copied()
                .unwrap_or((-i32::from(WIDTH), target));
            if let Ok(raw) = x.values(id, x.a._NET_WM_ICON)
                && let Some(pixels) = crate::icon::small(&raw)
            {
                self.icons.insert(id, pixels);
            }
            let w = x.window(WIDTH, HEIGHT, true)?;
            self.motion.push((w, left, top, target));
            x.identify(w, "XStage")?;
            x.c.configure_window(
                w,
                &ConfigureWindowAux::new()
                    .x(left)
                    .y(top)
                    .stack_mode(StackMode::ABOVE),
            )?;
            self.cards.push((w, id, name));
            x.c.map_window(w)?;
            self.paint(x, w)?;
        }
        self.since = Instant::now();
        Ok(())
    }
    pub fn animate(&mut self, x: &X, now: Instant) -> Result<()> {
        if self.motion.is_empty() {
            return Ok(());
        }
        let t = (now.saturating_duration_since(self.since).as_secs_f32() / 0.35).min(1.0);
        let ease = 1.0 - (1.0 - t).powi(3);
        let lerp = |a: i32, b: i32| a + ((b - a) as f32 * ease).round() as i32;
        for &(w, left, top, target) in &self.motion {
            x.c.configure_window(
                w,
                &ConfigureWindowAux::new()
                    .x(lerp(left, 10))
                    .y(lerp(top, target)),
            )?;
        }
        if t >= 1. {
            self.motion.clear();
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
        self.rect(x, w, (0, 0, WIDTH, HEIGHT), 0x171b26)?;
        self.rect(x, w, (0, 0, 2, HEIGHT), 0x76ceff)?;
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
            self.label(x, w, 39, 107, title)
        } else {
            self.label(x, w, 10, 107, title)
        }
    }
}
