//! XStage as a library, for programs that ship it: [`run`] is all of it.
//! `main.rs` is the program on its own.

mod accent;
mod carry;
mod icon;
#[cfg(windows)]
mod native;
mod picture;
mod reveal;
mod scenes;
mod shot;
mod transition;
mod ui;
mod x;
use scenes::{Id, Scenes};
use std::{
    collections::VecDeque,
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
    leaving: Option<reveal::Leaving>,
    carry: carry::Carry,
    /// A window put back among the cards, and where it was before it was
    /// dragged there: where it returns to.
    home: Option<(Id, Rectangle)>,
    trail: reveal::Overlay,
    started: Instant,
    path: PathBuf,
    settle: Instant,
    desk: Option<u32>,
    /// The frame asked for is there: time for the next.
    frame: bool,
    /// Came in while something else was waited for.
    pending: VecDeque<Event>,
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
        self.finish_leaving()?;
        self.restore();
        self.scenes = Scenes::default();
        self.ui.images.clear();
        self.ui.bounds.clear();
        self.ui.overlap = false;
        self.ui.drag = None;
        self.ui.carried = None;
        self.carry = Default::default();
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
    /// Shows the windows the picture on its way stands for.
    fn show_revealed(&mut self) {
        if let Some(r) = &mut self.reveal
            && r.shown.is_none()
        {
            r.shown = Some(Instant::now());
            let (from, target, time) = (r.from, r.target, r.time);
            let incoming = std::mem::take(&mut r.incoming);
            for &id in &incoming {
                self.transitions.prepare(&self.x, id, Some(from));
            }
            self.show(incoming, Some(target), time);
        }
    }
    fn finish_reveal(&mut self) -> Result<()> {
        self.show_revealed();
        if self.reveal.take().is_some() {
            self.overlay.park(&self.x)?;
        }
        Ok(())
    }
    fn finish_leaving(&mut self) -> Result<()> {
        self.ui.land(&self.x)?;
        if self.leaving.take().is_some() {
            self.trail.park(&self.x)?;
        }
        Ok(())
    }
    /// The next frame of the pictures on their way.
    fn fly(&mut self) -> Result<()> {
        use reveal::{Leaving, Reveal};
        if let Some(l) = &mut self.leaving {
            let gone = match l.landed {
                None => {
                    if l.flight.draw(&self.x, &mut self.trail).unwrap_or(true) {
                        l.landed = Some(Instant::now());
                        self.ui.land(&self.x)?;
                    }
                    false
                }
                Some(at) => (l.flight).arrived(&self.x, &mut self.trail, at, Leaving::HOLD)?,
            };
            if gone {
                self.finish_leaving()?;
            }
        }
        if let Some(r) = &mut self.reveal {
            let gone = match r.shown {
                None => {
                    if r.flight.draw(&self.x, &mut self.overlay).unwrap_or(true) {
                        self.show_revealed();
                    }
                    false
                }
                Some(at) => (r.flight).arrived(&self.x, &mut self.overlay, at, Reveal::HOLD)?,
            };
            if gone {
                self.finish_reveal()?;
            } else if self.reveal.as_ref().is_some_and(|r| r.shown.is_some()) {
                self.overlay.raise(&self.x)?;
            }
        }
        Ok(())
    }
    /// Whose frames the animation that runs now goes by.
    fn moving(&self) -> Option<Id> {
        if self.reveal.is_some() {
            Some(self.overlay.window)
        } else if self.leaving.is_some() {
            Some(self.trail.window)
        } else if self.ui.moving || self.ui.drag.is_some() {
            self.ui.cards.first().map(|c| c.w)
        } else {
            None
        }
    }
    /// Handles what came in. False to quit.
    fn events(&mut self) -> Result<bool> {
        while let Some(e) = match self.pending.pop_front() {
            Some(e) => Some(e),
            None => self.x.c.poll_for_event()?,
        } {
            if !self.event(e)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
    /// Waits for the display's next frame while something moves, else a
    /// little. False to quit.
    fn rest(&mut self, since: Instant) -> Result<bool> {
        let tick = Duration::from_millis(16);
        self.frame = false;
        let told = match self.moving() {
            Some(w) => self.x.await_frame(w)?,
            None => false,
        };
        self.x.c.flush()?;
        if !told {
            thread::sleep(tick.saturating_sub(since.elapsed()));
            return self.events();
        }
        // Frames of windows off the screen may not come.
        while !self.frame && since.elapsed() < tick * 2 {
            thread::sleep(Duration::from_micros(500));
            if !self.events()? {
                return Ok(false);
            }
        }
        Ok(true)
    }
    /// Waits until what was drawn in a popup is on the screen.
    fn seen(&mut self, w: Id) -> Result<()> {
        // The frame that begins next has it, and is shown by the second one
        // after that.
        for _ in 0..3 {
            let told = self.x.await_frame(w)?;
            self.x.c.flush()?;
            if !told {
                thread::sleep(Duration::from_millis(16));
                continue;
            }
            let since = Instant::now();
            while since.elapsed() < Duration::from_millis(30) {
                match self.x.c.poll_for_event()? {
                    Some(Event::PresentCompleteNotify(e)) if e.window == w => break,
                    Some(e) => self.pending.push_back(e),
                    None => thread::sleep(Duration::from_micros(500)),
                }
            }
        }
        Ok(())
    }
    /// Covers the windows about to go with their pictures. Where those fly
    /// is only known once there is a card.
    fn leave(&mut self, gone: &[Id]) -> Result<()> {
        let cards = self.scenes.cards();
        let Some((id, _, group)) = cards.iter().find(|c| gone.contains(&c.0)) else {
            return Ok(());
        };
        let id = *id;
        let group: Vec<Id> = (group.iter().copied())
            .filter(|w| gone.contains(w))
            .collect();
        if let Some(mut flight) = reveal::Flight::new(&self.ui, &group)
            && flight.draw(&self.x, &mut self.trail).is_ok()
        {
            self.ui.awaited = Some(id);
            self.leaving = Some(reveal::Leaving {
                flight,
                id,
                landed: None,
            });
            self.seen(self.trail.window)?;
        }
        Ok(())
    }
    /// Follows a window the user drags, and puts it back among the cards
    /// when it is dropped on them.
    fn follow(&mut self, now: Instant) -> Result<()> {
        if !self.ui.enabled || self.ui.drag.is_some() {
            return Ok(());
        }
        let Some(p) = self.carry.pointer(&self.x, self.control, now)? else {
            return Ok(());
        };
        let group = (self.scenes.current()).map_or(&[][..], |i| &self.scenes.groups[i]);
        let step = self.carry.step(&p, group, |id| {
            self.x
                .viewable(id)
                .then(|| self.x.bounds(id).ok())
                .flatten()
        });
        self.ui.carried = None;
        match step {
            carry::Step::Nothing => {}
            carry::Step::Carried => {
                self.ui.carried = Some((p.root_x, p.root_y));
                self.ui.outside |= self.carry.pressed > ui::WIDTH as i16;
            }
            carry::Step::Dropped(id, home) => {
                let onto = match self.ui.drop_at((p.root_x, p.root_y)) {
                    Some(ui::Drop::Onto(card)) => Some(card),
                    Some(ui::Drop::Beside) => None,
                    None => return Ok(()),
                };
                self.finish_reveal()?;
                if self.scenes.put_back(id, onto) {
                    self.home = Some((id, home));
                    self.refresh(self.scenes.active, 0)?;
                    self.home = None;
                }
            }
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
        // Minimized by the user: the picture is from when the window came up
        // (an X client's is black then) or became active. PawShell's server
        // still has X clients' pixels, others are unmapped by now.
        for &id in &flights {
            if self.x.viewable(id)
                && let Ok(p) = self.x.capture(id)
            {
                self.ui.images.insert(id, p);
            }
        }
        let focus = explicit.or_else(|| {
            let focus = self.x.first(self.x.root, self.x.a._NET_ACTIVE_WINDOW);
            focus.filter(|id| self.scenes.leaving != Some(*id))
        });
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
        if previous.is_some() || self.home.is_some() {
            flights.extend_from_slice(&hide);
        }
        self.ui.overlap = false;
        for w in clients
            .iter()
            .filter(|w| !w.hidden && !hide.contains(&w.id))
        {
            if let Ok(r) = self.x.bounds(w.id) {
                self.ui.overlap |= i32::from(r.x) < i32::from(ui::EDGE) + 10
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
        self.finish_leaving()?;
        self.leave(&flights)?;
        for id in hide {
            if let Some((_, r)) = self.home.filter(|h| h.0 == id) {
                self.x.place(id, r.x, r.y)?;
            }
            // The window manager's own animation does not cross the screen.
            let place = self.ui.bounds.get(&id).copied();
            self.transitions.prepare(&self.x, id, place);
            if self.x.hide(id).is_ok() {
                self.scenes.owned.insert(id);
            }
        }
        // Where they come back to: not where they were dropped.
        for &id in &show {
            if let Ok(r) = self.x.bounds(id)
                && i32::from(r.x) + i32::from(r.width) > 0
                && i32::from(r.y) + i32::from(r.height) > 0
            {
                self.ui.bounds.insert(id, r);
            }
        }
        if let Some(id) = explicit.filter(|id| show.contains(id))
            && let Some(from) = self.ui.slot(id)
            && let Some(mut flight) = {
                let mut group = show.clone();
                group.sort_by_key(|w| *w == id);
                reveal::Flight::new(&self.ui, &group)
            }
        {
            flight.enter(from);
            self.reveal = Some(reveal::Reveal {
                flight,
                from,
                target: id,
                time,
                incoming: show,
                shown: None,
            });
        } else if changed || explicit.is_some() {
            self.show(show, explicit, time);
        }
        self.ui.layout(&self.x, &self.scenes, &flights)?;
        if let Some(l) = &mut self.leaving {
            match self.ui.slot(l.id) {
                Some(slot) => l.flight.leave(slot),
                None => self.finish_leaving()?,
            }
        }
        // Whole pictures are large: kept only for what may fly next.
        let current = self.scenes.current();
        for (id, p) in &mut self.ui.images {
            if self.scenes.index(*id) != current
                && self.ui.cards.iter().all(|c| !c.group.contains(id))
            {
                p.reduce(&self.x)?;
            }
        }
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
            Event::PresentCompleteNotify(_) => self.frame = true,
            Event::Expose(e) if e.count == 0 => self.ui.paint(&self.x, e.window)?,
            Event::ButtonPress(e) if e.detail == 1 => {
                if let Some(card) = self.ui.cards.iter().find(|c| c.w == e.event) {
                    self.ui.drag = Some(ui::Drag {
                        id: card.id,
                        x: e.root_x,
                        y: e.root_y,
                    });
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
                    if e.event_y >= ui::MENU_SPLIT {
                        return Ok(false);
                    }
                    self.toggle()?;
                }
            }
            Event::ButtonRelease(e) if self.ui.enabled => {
                self.ui.close_menu(&self.x)?;
                self.finish_reveal()?;
                if e.detail == 1
                    && let Some(drag) = self.ui.drag.take()
                {
                    if e.root_x.saturating_sub(drag.x) > 40 && e.root_x > ui::WIDTH as i16 {
                        self.scenes.pull(drag.id);
                    } else if drag.moved(e.root_x, e.root_y) {
                        // Neither a click nor a drop: the card goes back.
                        self.ui.settle(&self.x)?;
                        return Ok(true);
                    }
                    self.refresh(Some(drag.id), e.time)?;
                } else if e.detail == 2 && self.ui.cards.iter().any(|c| c.w == e.event) {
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
            if !self.events()? {
                return Ok(());
            }
            let now = Instant::now();
            self.transitions.cleanup(&self.x, false);
            let still = self.reveal.is_none() && self.leaving.is_none() && self.ui.drag.is_none();
            if still && now >= next && now >= self.settle {
                self.refresh(None, 0)?;
                next = Instant::now() + Duration::from_millis(250);
            }
            let frame = Instant::now();
            self.follow(frame)?;
            self.ui.pointer(&self.x, frame)?;
            self.ui.animate(&self.x, frame)?;
            self.fly()?;
            if now >= check_tray {
                if self.x.check_compositor()? {
                    self.finish_leaving()?;
                    self.finish_reveal()?;
                    let trail = reveal::Overlay::new(&self.x, "XStage trail")?;
                    std::mem::replace(&mut self.trail, trail).destroy(&self.x)?;
                    let overlay = reveal::Overlay::new(&self.x, "XStage reveal")?;
                    std::mem::replace(&mut self.overlay, overlay).destroy(&self.x)?;
                    self.ui.rebuild(&self.x)?;
                }
                self.ui.follow_accent(&self.x)?;
                self.ui.dock(&self.x)?;
                check_tray = now + Duration::from_secs(1);
            }
            if !self.rest(frame)? {
                return Ok(());
            }
        }
        Ok(())
    }
}
impl Drop for App {
    fn drop(&mut self) {
        self.restore();
    }
}

/// Runs XStage with the process's command line, until it is told to quit.
/// `enabled`: whether it manages windows from the first start, before the
/// user has turned it on or off.
pub fn run(enabled: bool) -> Result<()> {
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
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => enabled,
        Err(e) => return Err(e.into()),
    };
    let ui = Ui::new(&x, saved)?;
    let trail = reveal::Overlay::new(&x, "XStage trail")?;
    let overlay = reveal::Overlay::new(&x, "XStage reveal")?;
    let mut app = App {
        x,
        ui,
        control,
        scenes: Scenes::default(),
        transitions: Default::default(),
        reveal: None,
        overlay,
        leaving: None,
        carry: Default::default(),
        home: None,
        trail,
        started,
        path,
        settle: started,
        desk: None,
        frame: false,
        pending: VecDeque::new(),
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
