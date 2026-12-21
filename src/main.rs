#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod icon;
#[cfg(windows)]
mod native;
mod reveal;
mod scenes;
mod transition;
mod ui;
mod x;
use scenes::{Id, Scenes};
use std::{
    env, fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use ui::{Ui, status};
use x::X;
use x11rb::{
    connection::Connection,
    protocol::{Event, xproto::*},
    wrapper::ConnectionExt as _,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const GRACE: Duration = Duration::from_secs(15);
const RELAUNCH: u32 = 1;
const TOGGLE: u32 = 2;
const QUIT: u32 = 3;
fn should_toggle(action: u32, elapsed: Duration) -> bool {
    action == TOGGLE || (action == RELAUNCH && elapsed >= GRACE)
}
fn state_file() -> Result<PathBuf> {
    let base = env::var_os("XSTAGE_STATE_DIR")
        .or_else(|| {
            env::var_os(if cfg!(windows) {
                "LOCALAPPDATA"
            } else {
                "XDG_STATE_HOME"
            })
        })
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .ok_or("no state directory")?;
    let dir = base.join("xstage");
    fs::create_dir_all(&dir)?;
    Ok(dir.join("enabled"))
}
struct App {
    x: X,
    ui: Ui,
    control: Id,
    scenes: Scenes,
    transitions: transition::Transitions,
    reveal: Option<reveal::Reveal>,
    overlay: reveal::Overlay,
    started: Instant,
    path: PathBuf,
    settle: Instant,
    desk: Option<u32>,
}
impl App {
    fn publish(&self) -> Result<()> {
        self.x.c.change_property32(
            PropMode::REPLACE,
            self.control,
            self.x.a._XSTAGE_ENABLED,
            AtomEnum::CARDINAL,
            &[self.ui.enabled as u32],
        )?;
        self.x.c.flush()?;
        Ok(())
    }
    fn restore(&mut self) {
        self.transitions.cleanup(&self.x, true);
        for w in self.scenes.owned.drain() {
            let _ = self.x.show(w);
        }
        let _ = self.x.c.flush();
    }
    fn reset(&mut self) -> Result<()> {
        if self.reveal.take().is_some() {
            self.overlay.park(&self.x)?;
        }
        self.restore();
        self.scenes = Scenes::default();
        self.ui.images.clear();
        self.ui.bounds.clear();
        self.ui.overlap = false;
        self.ui.drag = None;
        self.ui.layout(&self.x, &self.scenes, &[])
    }
    fn toggle(&mut self) -> Result<()> {
        let on = !self.ui.enabled;
        if !on {
            self.reset()?;
        }
        self.ui.update(&self.x, on)?;
        if on {
            self.refresh(None, 0)?;
        }
        self.publish()?;
        let temp = self
            .path
            .with_extension(format!("tmp-{}", std::process::id()));
        if let Err(e) = fs::write(&temp, status(on)).and_then(|_| fs::rename(&temp, &self.path)) {
            eprintln!("Cannot persist XStage state: {e}");
        }
        Ok(())
    }
    fn show(&mut self, windows: Vec<Id>, focus: Option<Id>, time: u32) {
        for id in windows {
            if self.x.show(id).is_ok() {
                self.scenes.shown(id);
            }
        }
        if let Some(id) = focus.filter(|id| self.scenes.index(*id).is_some()) {
            let _ = self.x.focus(id, time);
        }
        self.settle = Instant::now() + Duration::from_millis(155);
    }
    fn finish_reveal(&mut self) -> Result<()> {
        if let Some(mut r) = self.reveal.take() {
            for &id in &r.incoming {
                self.transitions.prepare(&self.x, id, Some(r.from));
            }
            self.show(std::mem::take(&mut r.incoming), Some(r.target), r.time);
            self.overlay.park(&self.x)?;
        }
        Ok(())
    }
    fn refresh(&mut self, explicit: Option<Id>, time: u32) -> Result<()> {
        if !self.ui.enabled {
            return Ok(());
        }
        let desk = self.x.first(self.x.root, self.x.a._NET_CURRENT_DESKTOP);
        if self.desk != desk {
            self.reset()?;
            self.desk = desk;
        }
        let clients = self.x.clients()?;
        let previous = self.scenes.active;
        let mut flights = self.scenes.sync(&clients);
        self.ui
            .bounds
            .retain(|id, _| self.scenes.index(*id).is_some());
        self.ui
            .images
            .retain(|id, _| self.scenes.index(*id).is_some());
        let focus = explicit.or_else(|| self.x.first(self.x.root, self.x.a._NET_ACTIVE_WINDOW));
        if let Some(id) = focus
            && clients
                .iter()
                .any(|w| w.id == id && (explicit.is_some() || !w.hidden))
        {
            if explicit.is_none() {
                self.scenes.owned.remove(&id);
            }
            self.scenes.select(id);
        }
        let (show, hide) = self.scenes.changes(&clients, explicit);
        if previous.is_some() {
            flights.extend_from_slice(&hide);
        }
        self.ui.overlap = false;
        for w in clients
            .iter()
            .filter(|w| !w.hidden && !hide.contains(&w.id))
        {
            if let Ok(r) = self.x.bounds(w.id) {
                self.ui.overlap |= i32::from(r.x) < i32::from(ui::WIDTH) + 10
                    && i32::from(r.x) + i32::from(r.width) > 0;
                self.ui.bounds.insert(w.id, r);
            }
            // Native minimize notifications arrive after the drawable disappears.
            if (!self.ui.images.contains_key(&w.id)
                || (Some(w.id) == self.scenes.active && previous != self.scenes.active))
                && let Ok(p) = self.x.capture(w.id)
            {
                self.ui.images.insert(w.id, p);
            }
        }
        let changed = !show.is_empty() || !hide.is_empty();
        // Capture outgoing windows before any incoming window can obscure them.
        for &id in &hide {
            if let Ok(r) = self.x.bounds(id) {
                self.ui.bounds.insert(id, r);
            }
            if let Ok(p) = self.x.capture(id) {
                self.ui.images.insert(id, p);
            }
        }
        for id in hide {
            self.transitions.prepare(&self.x, id, None);
            if self.x.hide(id).is_ok() {
                self.scenes.owned.insert(id);
            }
        }
        if let Some(id) = explicit.filter(|id| show.contains(id))
            && let Ok(Some(mut r)) = reveal::Reveal::start(&self.x, &self.ui, id, time)
        {
            r.incoming = show;
            self.reveal = Some(r);
        } else if changed || explicit.is_some() {
            self.show(show, explicit, time);
        }
        self.ui.layout(&self.x, &self.scenes, &flights)?;
        self.x.c.flush()?;
        Ok(())
    }
    fn event(&mut self, e: Event) -> Result<bool> {
        match e {
            Event::ClientMessage(m)
                if m.window == self.control
                    && m.type_ == self.x.a._XSTAGE_CONTROL
                    && m.format == 32 =>
            {
                let action = m.data.as_data32()[0];
                if action == QUIT {
                    return Ok(false);
                }
                if should_toggle(action, self.started.elapsed()) {
                    self.toggle()?;
                }
            }
            Event::SelectionClear(e) if e.selection == self.x.singleton => return Ok(false),
            Event::DestroyNotify(e) if e.window == self.ui.icon => self.ui.icon = 0,
            Event::Expose(e) if e.count == 0 => self.ui.paint(&self.x, e.window)?,
            Event::ButtonPress(e) if e.detail == 1 => {
                if let Some(&(_, id, _)) = self.ui.cards.iter().find(|c| c.0 == e.event) {
                    self.ui.drag = Some((id, e.root_x, e.root_y));
                }
            }
            Event::ButtonRelease(e) if e.event == self.ui.icon => match e.detail {
                1 => {
                    self.ui.close_menu(&self.x)?;
                    self.toggle()?;
                }
                3 => self.ui.popup(&self.x)?,
                _ => {}
            },
            Event::ButtonRelease(e) if e.event == self.ui.menu => {
                self.ui.close_menu(&self.x)?;
                if e.detail == 1 {
                    if e.event_y >= 29 {
                        return Ok(false);
                    }
                    self.toggle()?;
                }
            }
            Event::ButtonRelease(e) if self.ui.enabled => {
                self.ui.close_menu(&self.x)?;
                self.finish_reveal()?;
                if e.detail == 1
                    && let Some((id, x, _)) = self.ui.drag.take()
                {
                    if e.root_x.saturating_sub(x) > 40 && e.root_x > ui::WIDTH as i16 + 10 {
                        self.scenes.pull(id);
                    }
                    self.refresh(Some(id), e.time)?;
                } else if e.detail == 2 && self.ui.cards.iter().any(|c| c.0 == e.event) {
                    self.scenes.split();
                    self.refresh(self.scenes.active, e.time)?;
                }
            }
            _ => {}
        }
        Ok(true)
    }
    fn run(&mut self) -> Result<()> {
        let stop = Arc::new(AtomicBool::new(false));
        let signal = stop.clone();
        ctrlc::set_handler(move || signal.store(true, Ordering::Relaxed))?;
        self.publish()?;
        self.ui.dock(&self.x)?;
        let mut next = Instant::now();
        let mut check_tray = Instant::now() + Duration::from_secs(1);
        while !stop.load(Ordering::Relaxed) {
            while let Some(e) = self.x.c.poll_for_event()? {
                if !self.event(e)? {
                    return Ok(());
                }
            }
            let now = Instant::now();
            self.transitions.cleanup(&self.x, false);
            if self.reveal.is_none() && now >= next && now >= self.settle && self.ui.drag.is_none()
            {
                self.refresh(None, 0)?;
                next = Instant::now() + Duration::from_millis(250);
            }
            let frame = Instant::now();
            self.ui.pointer(&self.x, frame)?;
            self.ui.animate(&self.x, frame)?;
            if let Some(r) = &mut self.reveal
                && r.draw(&self.x, &self.ui, &self.overlay).unwrap_or(true)
            {
                self.finish_reveal()?;
            }
            if now >= check_tray {
                self.ui.dock(&self.x)?;
                check_tray = now + Duration::from_secs(1);
            }
            self.x.c.flush()?;
            thread::sleep(Duration::from_millis(16).saturating_sub(frame.elapsed()));
        }
        Ok(())
    }
}
impl Drop for App {
    fn drop(&mut self) {
        self.restore();
    }
}

fn main() -> Result<()> {
    let started = Instant::now();
    let arg = env::args().nth(1);
    let command = match arg.as_deref() {
        None => RELAUNCH,
        Some("--toggle") => TOGGLE,
        Some("--quit") => QUIT,
        Some("--status") => 0,
        Some("--help" | "-h") => {
            println!("xstage [--toggle | --status | --quit]");
            return Ok(());
        }
        _ => return Err("unknown argument, see --help".into()),
    };
    let x = X::open()?;
    // A separate unmapped control window survives tray restarts.
    if !x.paw {
        x.c.grab_server()?;
    }
    let owner = x.owner(x.singleton)?;
    if owner != 0 || command == 0 || command == QUIT {
        if !x.paw {
            x.c.ungrab_server()?;
        }
        if owner == 0 {
            println!("Stopped");
        } else if command == 0 {
            println!("{}", status(x.first(owner, x.a._XSTAGE_ENABLED) == Some(1)));
        } else {
            x.send(owner, owner, x.a._XSTAGE_CONTROL, [command, 0, 0, 0, 0])?;
        }
        x.c.flush()?;
        return Ok(());
    }
    let control = x.window(1, 1, false)?;
    x.c.set_selection_owner(control, x.singleton, 0u32)?;
    if !x.paw {
        x.c.ungrab_server()?;
    }
    if x.owner(x.singleton)? != control {
        return Ok(());
    }
    let path = state_file()?;
    let saved = match fs::read_to_string(&path) {
        Ok(s) => s.trim() != "Disabled",
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Err(e) => return Err(e.into()),
    };
    let ui = Ui::new(&x, saved)?;
    let overlay = reveal::Overlay::new(&x)?;
    let mut app = App {
        x,
        ui,
        control,
        scenes: Scenes::default(),
        transitions: Default::default(),
        reveal: None,
        overlay,
        started,
        path,
        settle: started,
        desk: None,
    };
    if command == TOGGLE {
        app.toggle()?;
    }
    app.run()
}

#[test]
fn grace_is_only_for_relaunch() {
    assert!(!should_toggle(RELAUNCH, Duration::from_millis(14999)));
    assert!(should_toggle(RELAUNCH, GRACE));
    assert!(should_toggle(TOGGLE, Duration::ZERO));
}
