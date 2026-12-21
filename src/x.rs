use crate::{
    Result,
    scenes::{Client, Id},
};
use x11rb::{
    connection::Connection, protocol::xproto::*, rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};
x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        _NET_ACTIVE_WINDOW, _NET_CLIENT_LIST, _NET_WM_DESKTOP, _NET_CURRENT_DESKTOP,
        _NET_WM_STATE, _NET_WM_STATE_HIDDEN, _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_WINDOW_TYPE, _NET_WM_WINDOW_TYPE_NORMAL, _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_NAME, _NET_WM_ICON_GEOMETRY, _NET_WM_ICON, _NET_WM_PID, UTF8_STRING, WM_CHANGE_STATE, WM_STATE,
        _NET_SYSTEM_TRAY_OPCODE, _XEMBED_INFO, _XSTAGE_CONTROL, _XSTAGE_ENABLED,
    }
}
pub struct X {
    pub c: RustConnection,
    pub a: Atoms,
    pub root: Id,
    pub paw: bool,
    pub tray: Atom,
    pub singleton: Atom,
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
        Ok(Self {
            c,
            a,
            root,
            paw,
            tray,
            singleton,
        })
    }
    pub fn owner(&self, sel: Atom) -> Result<Id> {
        Ok(self.c.get_selection_owner(sel)?.reply()?.owner)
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
        let w = self.c.generate_id()?;
        self.c.create_window(
            0,
            w,
            self.root,
            0,
            0,
            width,
            height,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new()
                .override_redirect(u32::from(popup))
                .background_pixel(0x171b26)
                .event_mask(
                    EventMask::EXPOSURE
                        | EventMask::BUTTON_PRESS
                        | EventMask::BUTTON_RELEASE
                        | EventMask::STRUCTURE_NOTIFY,
                ),
        )?;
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
    pub fn clients(&self) -> Result<Vec<Client>> {
        let a = &self.a;
        let desk = self.first(self.root, a._NET_CURRENT_DESKTOP);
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
            if states.contains(&a._NET_WM_STATE_SKIP_TASKBAR) {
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
    pub fn hide(&self, id: Id) -> Result<()> {
        if self.paw {
            self.c.unmap_window(id)?.check()?;
        } else {
            self.send(self.root, id, self.a.WM_CHANGE_STATE, [3, 0, 0, 0, 0])?;
        }
        Ok(())
    }
    pub fn show(&self, id: Id) -> Result<()> {
        self.c.map_window(id)?.check()?;
        Ok(())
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
        let read = |drawable| -> Result<Vec<u8>> {
            Ok(self
                .c
                .get_image(ImageFormat::Z_PIXMAP, drawable, 0, 0, w, h, u32::MAX)?
                .reply()?
                .data)
        };
        #[cfg(feature = "composite")]
        let from_pixmap = (|| -> Option<Vec<u8>> {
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
            let result = read(pix).ok();
            let _ = self.c.free_pixmap(pix);
            result
        })();
        #[cfg(not(feature = "composite"))]
        let from_pixmap: Option<Vec<u8>> = None;
        let data = match from_pixmap {
            Some(bytes) => bytes,
            None => read(id)?,
        };
        if data.len() != w as usize * h as usize * 4 {
            return Err("unsupported pixel format".into());
        }
        let scale = (154. / w as f32).min(82. / h as f32);
        let width = ((w as f32 * scale) as u16).max(1);
        let height = ((h as f32 * scale) as u16).max(1);
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height as usize {
            for x in 0..width as usize {
                let p = 4
                    * ((y * h as usize / height as usize) * w as usize
                        + x * w as usize / width as usize);
                pixels.extend_from_slice(&data[p..p + 4]);
            }
        }
        Ok(Preview {
            width,
            height,
            pixels,
        })
    }
}
pub struct Preview {
    pub width: u16,
    pub height: u16,
    pub pixels: Vec<u8>,
}
