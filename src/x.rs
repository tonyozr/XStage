use crate::{
    Result,
    picture::Picture,
    scenes::{Client, Id},
    shot::{Formats, Shot},
};
use std::rc::Rc;
use x11rb::{
    connection::Connection,
    protocol::{
        present::{self, ConnectionExt as _},
        randr::ConnectionExt as _,
        xproto::*,
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};
x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        _NET_ACTIVE_WINDOW, _NET_CLIENT_LIST, _NET_CLIENT_LIST_STACKING, _NET_WM_DESKTOP, _NET_CURRENT_DESKTOP,
        _NET_DESKTOP_VIEWPORT, _PAW_SHOWN_DESKTOPS,
        _NET_WM_STATE, _NET_WM_STATE_HIDDEN, _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_WINDOW_TYPE, _NET_WM_WINDOW_TYPE_NORMAL, _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_NAME, _NET_WM_ICON_GEOMETRY, _NET_MOVERESIZE_WINDOW, _NET_RESTACK_WINDOW, _NET_WM_ICON, _NET_WM_PID, UTF8_STRING, WM_CHANGE_STATE, WM_STATE,
        WM_PROTOCOLS, WM_TAKE_FOCUS,
        _NET_SYSTEM_TRAY_OPCODE, _XEMBED_INFO, _XSTAGE_CONTROL, _XSTAGE_ENABLED,
        _XSETTINGS_SETTINGS,
    }
}
pub struct X {
    pub c: Rc<RustConnection>,
    pub a: Atoms,
    pub root: Id,
    pub paw: bool,
    pub tray: Atom,
    pub singleton: Atom,
    compositor: Atom,
    /// Owned by who tells the look of the desktop.
    settings: Atom,
    /// The 32-bit visual and its colormap.
    argb: Option<(Visualid, Colormap)>,
    /// Someone blends 32-bit windows with what is under them.
    pub blended: bool,
    /// RENDER, where the server has it.
    pub formats: Option<Formats>,
    /// The server tells of frames (Present).
    presents: bool,
    /// The monitors, the primary first, and the one this is for.
    pub monitors: Vec<Area>,
    pub area: Area,
}
/// The place of a monitor, or of something on it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
}
/// How far a rectangle's middle is from a monitor, squared.
fn off(monitor: Area, r: Area) -> i64 {
    let along = |start: i16, length: u16, at: i16, size: u16| {
        let middle = i64::from(at) + i64::from(size) / 2;
        let start = i64::from(start);
        middle - middle.clamp(start, start + i64::from(length.max(1)) - 1)
    };
    let dx = along(monitor.x, monitor.width, r.x, r.width);
    let dy = along(monitor.y, monitor.height, r.y, r.height);
    dx * dx + dy * dy
}
/// The monitor a window is on, by its middle; the nearest if on none.
fn holder(monitors: &[Area], r: Area) -> Option<Area> {
    monitors.iter().min_by_key(|m| off(**m, r)).copied()
}

#[test]
fn a_window_is_on_the_monitor_with_its_middle() {
    let at = |x, y, width, height| Area {
        x,
        y,
        width,
        height,
    };
    let all = [at(0, 0, 1000, 600), at(1000, 100, 800, 500)];
    assert_eq!(holder(&all, at(400, 50, 1100, 100)), Some(all[0]));
    assert_eq!(holder(&all, at(600, 50, 1100, 200)), Some(all[1]));
    // Reaching far out, and on none.
    assert_eq!(holder(&all, at(1700, 550, 900, 900)), Some(all[1]));
    assert_eq!(holder(&all, at(-900, 0, 100, 100)), Some(all[0]));
    assert_eq!(holder(&[], at(0, 0, 1, 1)), None);
}
fn app_label(class: &str, instance: &str, title: &str) -> String {
    for raw in [class, instance] {
        let name = raw
            .trim()
            .rsplit(['/', '\\', ':'])
            .next()
            .unwrap_or_default();
        let lower = name.to_ascii_lowercase();
        let code = lower
            .trim_start_matches("pid")
            .trim_start_matches(['-', '_', ':', ' ']);
        if !name.chars().any(char::is_alphabetic)
            || code.chars().all(|c| c.is_ascii_digit())
            || code
                .strip_prefix("0x")
                .is_some_and(|s| s.chars().all(|c| c.is_ascii_hexdigit()))
            || matches!(
                lower.as_str(),
                "unknown" | "application" | "chrome_widgetwin_1" | "applicationframehost"
            )
        {
            continue;
        }
        let name = if lower.ends_with(".exe") {
            &name[..name.len() - 4]
        } else if name.matches('.').count() >= 2 {
            name.rsplit('.').next().unwrap()
        } else {
            name
        };
        let known = match name.to_ascii_lowercase().as_str() {
            "msedge" => Some("Microsoft Edge"),
            "chrome" | "google-chrome" => Some("Google Chrome"),
            "code" | "code-oss" => Some("Visual Studio Code"),
            "winword" => Some("Microsoft Word"),
            "powerpnt" => Some("PowerPoint"),
            "explorer" => Some("File Explorer"),
            "windowsterminal" => Some("Windows Terminal"),
            "gnome-terminal-server" => Some("Terminal"),
            _ => None,
        };
        if let Some(label) = known {
            return label.into();
        }
        if !name.is_empty() {
            let mut chars = name.chars();
            return format!("{}{}", chars.next().unwrap().to_uppercase(), chars.as_str())
                .replace(['_', '-'], " ");
        }
    }
    title
        .rsplit_once(" - ")
        .map_or(title, |(_, app)| app)
        .trim()
        .to_owned()
}

#[test]
fn application_names() {
    assert_eq!(
        app_label(r"win32:C:\Apps\msedge.exe", "", "doc"),
        "Microsoft Edge"
    );
    assert_eq!(app_label("", "", "Отчёт - Блокнот"), "Блокнот");
    assert_eq!(app_label("Pid-123", "123", "file - Блокнот"), "Блокнот");
    assert_eq!(app_label("0xF123", "editor.exe", "doc"), "Editor");
    assert_eq!(app_label("org.gnome.Nautilus", "", "Home"), "Nautilus");
}

impl X {
    pub fn open() -> Result<Self> {
        let (c, n) = x11rb::connect(None)?;
        let screen = &c.setup().roots[n];
        let root = screen.root;
        let paw = c.setup().vendor == b"PawShell";
        let a = Atoms::new(&c)?.reply()?;
        let atom =
            |s: String| -> Result<u32> { Ok(c.intern_atom(false, s.as_bytes())?.reply()?.atom) };
        let tray = atom(format!("_NET_SYSTEM_TRAY_S{n}"))?;
        let singleton = atom(format!("_XSTAGE_S{n}"))?;
        let compositor = atom(format!("_NET_WM_CM_S{n}"))?;
        let settings = atom(format!("_XSETTINGS_S{n}"))?;
        let visual = c.setup().roots[n]
            .allowed_depths
            .iter()
            .filter(|d| d.depth == 32)
            .flat_map(|d| &d.visuals)
            .find(|v| v.class == VisualClass::TRUE_COLOR && v.red_mask == 0xff0000)
            .map(|v| v.visual_id);
        let argb = match visual {
            Some(visual) => {
                let map = c.generate_id()?;
                c.create_colormap(ColormapAlloc::NONE, map, root, visual)?;
                Some((visual, map))
            }
            None => None,
        };
        let formats = Formats::find(&c);
        let presents = c
            .query_extension(present::X11_EXTENSION_NAME.as_bytes())?
            .reply()?
            .present
            && c.present_query_version(1, 0)?.reply().is_ok();
        let mut x = Self {
            formats,
            presents,
            compositor,
            settings,
            argb,
            blended: false,
            c: Rc::new(c),
            a,
            root,
            paw,
            tray,
            singleton,
            monitors: vec![],
            area: Area::default(),
        };
        x.monitors = x.read_monitors()?;
        x.area = x.monitors[0];
        x.check_compositor()?;
        // Tells of a change of virtual desktops.
        let changes = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        x.c.change_window_attributes(root, &changes)?;
        Ok(x)
    }
    /// The monitors there are, the primary first.
    pub fn read_monitors(&self) -> Result<Vec<Area>> {
        let told = || -> Result<Vec<Area>> {
            let known = self.c.query_extension(b"RANDR")?.reply()?.present;
            let version = known
                .then(|| self.c.randr_query_version(1, 5))
                .transpose()?;
            let Some(version) = version.map(|v| v.reply()).transpose()? else {
                return Ok(vec![]);
            };
            if (version.major_version, version.minor_version) < (1, 5) {
                return Ok(vec![]);
            }
            let mut all = self
                .c
                .randr_get_monitors(self.root, true)?
                .reply()?
                .monitors;
            all.sort_by_key(|m| !m.primary);
            let mut found = vec![];
            for m in all {
                let area = Area {
                    x: m.x,
                    y: m.y,
                    width: m.width,
                    height: m.height,
                };
                // Two may show the same.
                if !found.contains(&area) && area.width > 0 && area.height > 0 {
                    found.push(area);
                }
            }
            Ok(found)
        };
        let found = told().unwrap_or_default();
        if !found.is_empty() {
            return Ok(found);
        }
        let root = self.c.get_geometry(self.root)?.reply()?;
        Ok(vec![Area {
            x: 0,
            y: 0,
            width: root.width,
            height: root.height,
        }])
    }
    /// Whether a window of these bounds is on this monitor.
    pub fn holds(&self, r: Rectangle) -> bool {
        let r = Area {
            x: r.x,
            y: r.y,
            width: r.width,
            height: r.height,
        };
        holder(&self.monitors, r).is_none_or(|m| m == self.area)
    }
    /// The windows on the screen, the topmost first.
    pub fn stacking(&self) -> Vec<Id> {
        let all = self.values(self.root, self.a._NET_CLIENT_LIST_STACKING);
        let mut all = all.unwrap_or_default();
        all.reverse();
        all
    }
    /// Whether 32-bit windows are see-through now. True when that changed.
    pub fn check_compositor(&mut self) -> Result<bool> {
        let blended = self.argb.is_some() && (self.paw || self.owner(self.compositor)? != 0);
        Ok(std::mem::replace(&mut self.blended, blended) != blended)
    }
    /// The depth cards are drawn at.
    pub fn depth(&self) -> u8 {
        if self.blended { 32 } else { 24 }
    }
    pub fn owner(&self, sel: Atom) -> Result<Id> {
        Ok(self.c.get_selection_owner(sel)?.reply()?.owner)
    }
    /// The desktop's accent colour, 0xRRGGBB, where it is told.
    pub fn accent(&self) -> Option<u32> {
        let owner = self.owner(self.settings).ok().filter(|w| *w != 0)?;
        let name = self.a._XSETTINGS_SETTINGS;
        let cookie = self.c.get_property(false, owner, name, name, 0, 65535);
        crate::accent::find(&cookie.ok()?.reply().ok()?.value)
    }
    pub fn values(&self, w: Id, atom: Atom) -> Result<Vec<u32>> {
        let r = self
            .c
            .get_property(false, w, atom, AtomEnum::ANY, 0, 65535)?
            .reply()?;
        Ok(r.value32().map(|v| v.collect()).unwrap_or_default())
    }
    pub fn first(&self, w: Id, atom: Atom) -> Option<u32> {
        self.values(w, atom).ok()?.first().copied()
    }
    pub fn text(&self, w: Id, atom: Atom) -> String {
        let Ok(cookie) = self.c.get_property(false, w, atom, AtomEnum::ANY, 0, 512) else {
            return String::new();
        };
        cookie
            .reply()
            .map(|r| {
                String::from_utf8_lossy(&r.value)
                    .trim_end_matches('\0')
                    .to_owned()
            })
            .unwrap_or_default()
    }
    pub fn identify(&self, w: Id, title: &str) -> Result<()> {
        let mode = PropMode::REPLACE;
        self.c.change_property8(
            mode,
            w,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            b"xstage\0XStage\0",
        )?;
        self.c.change_property32(
            mode,
            w,
            self.a._NET_WM_PID,
            AtomEnum::CARDINAL,
            &[std::process::id()],
        )?;
        self.title(w, title)
    }
    pub fn title(&self, w: Id, title: &str) -> Result<()> {
        self.c.change_property8(
            PropMode::REPLACE,
            w,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            title.as_bytes(),
        )?;
        self.c.change_property8(
            PropMode::REPLACE,
            w,
            self.a._NET_WM_NAME,
            self.a.UTF8_STRING,
            title.as_bytes(),
        )?;
        Ok(())
    }
    pub fn window(&self, width: u16, height: u16, popup: bool) -> Result<Id> {
        self.create(width, height, popup, None)
    }
    /// A popup that is see-through where the server can do that.
    pub fn card(&self, width: u16, height: u16) -> Result<Id> {
        self.create(width, height, true, self.argb.filter(|_| self.blended))
    }
    /// A tray icon: see-through where the server can do that, otherwise it
    /// shows the tray's own background.
    pub fn tray_icon(&self, size: u16) -> Result<Id> {
        let argb = self.argb.filter(|_| self.blended);
        let w = self.create(size, size, false, argb)?;
        if argb.is_none() {
            let aux = ChangeWindowAttributesAux::new().background_pixmap(Pixmap::from(1u32));
            self.c.change_window_attributes(w, &aux)?;
        }
        Ok(w)
    }
    fn create(
        &self,
        width: u16,
        height: u16,
        popup: bool,
        argb: Option<(Visualid, Colormap)>,
    ) -> Result<Id> {
        let w = self.c.generate_id()?;
        let mut values = CreateWindowAux::new()
            .override_redirect(u32::from(popup))
            .background_pixel(if argb.is_some() { 0 } else { 0x171b26 })
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::STRUCTURE_NOTIFY,
            );
        if let Some((_, map)) = argb {
            // Not the parent's depth: X wants both set.
            values = values.border_pixel(0).colormap(map);
        }
        self.c.create_window(
            argb.map_or(0, |_| 32),
            w,
            self.root,
            0,
            0,
            width,
            height,
            0,
            WindowClass::INPUT_OUTPUT,
            argb.map_or(0, |(visual, _)| visual),
            &values,
        )?;
        if popup && self.presents {
            let id = self.c.generate_id()?;
            let mask = present::EventMask::COMPLETE_NOTIFY;
            self.c.present_select_input(id, w, mask)?;
        }
        if popup {
            self.c.change_property32(
                PropMode::REPLACE,
                w,
                self.a._NET_WM_WINDOW_TYPE,
                AtomEnum::ATOM,
                &[self.a._NET_WM_WINDOW_TYPE_DOCK],
            )?;
        }
        Ok(w)
    }
    /// Asks to be told of a popup's next frame, by a CompleteNotify. False
    /// if the server cannot.
    pub fn await_frame(&self, w: Id) -> Result<bool> {
        if self.presents {
            self.c.present_notify_msc(w, 0, 0, 1, 0)?;
        }
        Ok(self.presents)
    }
    pub fn send(&self, dest: Id, window: Id, atom: Atom, data: [u32; 5]) -> Result<()> {
        let mask = if dest == self.root {
            EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT
        } else {
            EventMask::NO_EVENT
        };
        self.c
            .send_event(
                false,
                dest,
                mask,
                ClientMessageEvent::new(32, window, atom, data),
            )?
            .check()?;
        Ok(())
    }
    /// Whether a window never has the keyboard focus (ICCCM's "No Input"),
    /// as an on-screen keyboard: no scene of its own, it stays over them all.
    fn no_input(&self, id: Id) -> bool {
        let hints = self
            .values(id, AtomEnum::WM_HINTS.into())
            .unwrap_or_default();
        matches!(hints[..], [flags, 0, ..] if flags & 1 != 0)
            && !self
                .values(id, self.a.WM_PROTOCOLS)
                .unwrap_or_default()
                .contains(&self.a.WM_TAKE_FOCUS)
    }
    /// The virtual desktop shown on this monitor. They are common to all
    /// monitors, unless the viewports tell each one's monitor by its corner.
    pub fn desk(&self) -> Option<u32> {
        let a = &self.a;
        let current = self.first(self.root, a._NET_CURRENT_DESKTOP);
        if self.monitors.len() < 2 {
            return current;
        }
        let words = |atom| self.values(self.root, atom).unwrap_or_default();
        let corners = words(a._NET_DESKTOP_VIEWPORT);
        let corner = |n: u32| {
            let at = n as usize * 2;
            Some((*corners.get(at)? as i32, *corners.get(at + 1)? as i32))
        };
        let here = (i32::from(self.area.x), i32::from(self.area.y));
        let shown = current.into_iter().chain(words(a._PAW_SHOWN_DESKTOPS));
        let mut own = shown.filter(|n| corner(*n) == Some(here));
        own.next().or(current)
    }
    pub fn clients(&self) -> Result<Vec<Client>> {
        let a = &self.a;
        let desk = self.desk();
        let mut clients = vec![];
        for id in self.values(self.root, a._NET_CLIENT_LIST)? {
            if !self.paw
                && (self
                    .first(id, a._NET_WM_WINDOW_TYPE)
                    .is_some_and(|t| t != a._NET_WM_WINDOW_TYPE_NORMAL)
                    || self.first(id, AtomEnum::WM_TRANSIENT_FOR.into()).is_some()
                    || self
                        .first(id, a._NET_WM_DESKTOP)
                        .is_some_and(|d| d == u32::MAX || desk.is_some_and(|current| current != d)))
            {
                continue;
            }
            let Ok(states) = self.values(id, a._NET_WM_STATE) else {
                continue;
            };
            if states.contains(&a._NET_WM_STATE_SKIP_TASKBAR) || self.no_input(id) {
                continue;
            }
            let class = self.text(id, AtomEnum::WM_CLASS.into());
            let app = class.split('\0').nth(1).unwrap_or(&class).trim();
            if (!self.paw && app.is_empty()) || app.eq_ignore_ascii_case("xstage") {
                continue;
            }
            let mut title = self.text(id, a._NET_WM_NAME);
            if title.is_empty() {
                title = self.text(id, AtomEnum::WM_NAME.into());
            }
            if title.is_empty() {
                continue;
            }
            let label = app_label(app, class.split('\0').next().unwrap_or_default(), &title);
            let hidden = states.contains(&a._NET_WM_STATE_HIDDEN)
                || (!self.paw && self.first(id, a.WM_STATE) == Some(3));
            clients.push(Client {
                id,
                app: if app.is_empty() {
                    self.first(id, a._NET_WM_PID)
                        .filter(|pid| *pid != 0)
                        .map_or_else(|| format!("window:{id}"), |pid| format!("pid:{pid}"))
                } else {
                    app.to_owned()
                },
                label,
                hidden,
            });
        }
        Ok(clients)
    }
    pub fn bounds(&self, id: Id) -> Result<Rectangle> {
        let geometry = self.c.get_geometry(id)?;
        let position = self.c.translate_coordinates(id, self.root, 0, 0)?.reply()?;
        let g = geometry.reply()?;
        Ok(Rectangle {
            x: position.dst_x,
            y: position.dst_y,
            width: g.width,
            height: g.height,
        })
    }
    /// Moves a window so that its [`X::bounds`] start there.
    pub fn place(&self, id: Id, x: i16, y: i16) -> Result<()> {
        let (x, y) = (i32::from(x), i32::from(y));
        if self.paw {
            let place = ConfigureWindowAux::new().x(x).y(y);
            self.c.configure_window(id, &place)?;
            return Ok(());
        }
        // Static gravity: the window's own corner, not its frame's. From a
        // pager, with x and y given.
        const FLAGS: u32 = 10 | 1 << 8 | 1 << 9 | 2 << 12;
        let data = [FLAGS, x as u32, y as u32, 0, 0];
        self.send(self.root, id, self.a._NET_MOVERESIZE_WINDOW, data)
    }
    pub fn viewable(&self, id: Id) -> bool {
        let asked = self.c.get_window_attributes(id).ok();
        asked
            .and_then(|c| c.reply().ok())
            .is_some_and(|a| a.map_state == MapState::VIEWABLE)
    }
    pub fn hide(&self, id: Id) -> Result<()> {
        self.send(self.root, id, self.a.WM_CHANGE_STATE, [3, 0, 0, 0, 0])
    }
    pub fn show(&self, id: Id) -> Result<()> {
        self.c.map_window(id)?.check()?;
        Ok(())
    }
    /// Puts a window over the others, without the focus.
    pub fn raise(&self, id: Id) -> Result<()> {
        if self.paw {
            let above = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
            self.c.configure_window(id, &above)?;
            return Ok(());
        }
        let data = [2, 0, StackMode::ABOVE.into(), 0, 0];
        self.send(self.root, id, self.a._NET_RESTACK_WINDOW, data)
    }
    /// What stands for a window among the root's children: its frame, if a
    /// window manager gave it one.
    pub fn frame(&self, id: Id) -> Option<Id> {
        if self.paw {
            return Some(id);
        }
        let mut frame = id;
        loop {
            let tree = self.c.query_tree(frame).ok()?.reply().ok()?;
            match tree.parent {
                x11rb::NONE => return None,
                parent if parent == tree.root => return Some(frame),
                parent => frame = parent,
            }
        }
    }
    pub fn focus(&self, id: Id, time: u32) -> Result<()> {
        if self.paw {
            self.c
                .set_input_focus(InputFocus::PARENT, id, 0u32)?
                .check()?;
        } else {
            self.send(self.root, id, self.a._NET_ACTIVE_WINDOW, [2, time, 0, 0, 0])?;
        }
        Ok(())
    }
    // Read pixels just before iconifying. Core GetImage cannot guarantee obscured pixels.
    pub fn capture(&self, id: Id) -> Result<Preview> {
        let g = self.c.get_geometry(id)?.reply()?;
        let (w, h) = (g.width, g.height);
        if w == 0
            || h == 0
            || u32::from(w) * u32::from(h) > 16_000_000
            || !matches!(g.depth, 24 | 32)
        {
            return Err("unsupported image geometry".into());
        }
        #[cfg(feature = "composite")]
        let backing = (|| -> Option<Pixmap> {
            use x11rb::protocol::composite::ConnectionExt as _;
            if self.paw
                || !self
                    .c
                    .query_extension(b"Composite")
                    .ok()?
                    .reply()
                    .ok()?
                    .present
            {
                return None;
            }
            self.c.composite_query_version(0, 4).ok()?.reply().ok()?;
            // Name an existing backing store only. Never redirect the screen.
            let pix = self.c.generate_id().ok()?;
            self.c
                .composite_name_window_pixmap(id, pix)
                .ok()?
                .check()
                .ok()?;
            Some(pix)
        })();
        #[cfg(feature = "composite")]
        if let Some(pix) = backing {
            let preview = self.preview(pix, &g);
            self.c.free_pixmap(pix)?;
            return preview;
        }
        self.preview(id, &g)
    }
    fn preview(&self, drawable: Id, g: &GetGeometryReply) -> Result<Preview> {
        let (w, h) = (g.width, g.height);
        let (width, height) = crate::ui::fit(w.into(), h.into());
        let size = (width as u16, height as u16);
        if let Some(shot) = Shot::take(self, drawable, g)? {
            return Ok(Preview {
                size,
                image: Image::Whole(Rc::new(shot)),
            });
        }
        let data = self
            .c
            .get_image(ImageFormat::Z_PIXMAP, drawable, 0, 0, w, h, u32::MAX)?
            .reply()?
            .data;
        if data.len() != w as usize * h as usize * 4 {
            return Err("unsupported pixel format".into());
        }
        let full = Picture {
            width: w.into(),
            height: h.into(),
            // The fourth byte is undefined in 24-bit images.
            pixels: data
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| u32::from_le_bytes(*p) | 0xff00_0000)
                .collect(),
        };
        Ok(Preview {
            size,
            image: Image::Pixels(full.scaled(width, height)),
        })
    }
}

/// What a window showed when it was captured.
pub struct Preview {
    /// As large as the card shows it.
    pub size: (u16, u16),
    pub image: Image,
}
pub enum Image {
    /// All of it, for the animations between card and window. Only kept
    /// where one can start.
    Whole(Rc<Shot>),
    /// As large as the card shows it.
    Small(Shot),
    /// The same, here: the server has no RENDER.
    Pixels(Picture),
}
impl Preview {
    pub fn whole(&self) -> Option<Rc<Shot>> {
        match &self.image {
            Image::Whole(shot) => Some(shot.clone()),
            _ => None,
        }
    }
    /// Lets the whole picture go: it is large.
    pub fn reduce(&mut self, x: &X) -> Result<()> {
        if let Image::Whole(shot) = &self.image
            && let Some(small) = shot.reduced(x, self.size.0, self.size.1)?
        {
            self.image = Image::Small(small);
        }
        Ok(())
    }
}
