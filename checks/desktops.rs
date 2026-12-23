// Virtual desktops: scenes come back with theirs. Run as an example of a
// headless copy of paw-xserver, see TESTING.md.
use paw_xserver::{HostEvent, Pointer, native::*};
use std::{
    collections::BTreeSet,
    process::Command,
    sync::{Arc, Mutex},
    thread::sleep,
    time::{Duration, Instant},
};

type Changed = Box<dyn Fn() + Send + Sync>;
struct State {
    desk: u32,
    focus: u64,
    /// Bottom to top, with their desktops.
    windows: Vec<(u32, NativeWindow)>,
    /// To be shown once their desktop is.
    later: BTreeSet<u64>,
    /// How often one was minimized or shown.
    acts: usize,
    changed: Option<Changed>,
}
struct Host(Mutex<State>);
impl Host {
    fn on(&self, here: bool) -> Vec<NativeWindow> {
        let state = self.0.lock().unwrap();
        let there = |w: &&(u32, NativeWindow)| (w.0 == state.desk) == here;
        (state.windows.iter().filter(there))
            .map(|w| w.1.clone())
            .collect()
    }
    fn visible(&self) -> BTreeSet<u64> {
        let here = self.on(true);
        here.iter().filter(|w| !w.minimized).map(|w| w.id).collect()
    }
}
impl Native for Host {
    fn screen(&self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            w: 1440,
            h: 900,
        }
    }
    fn windows(&self) -> Vec<NativeWindow> {
        self.on(true)
    }
    fn elsewhere(&self) -> Vec<NativeWindow> {
        self.on(false)
    }
    fn window(&self, id: u64) -> Option<NativeWindow> {
        let state = self.0.lock().unwrap();
        let mut all = state.windows.iter();
        all.find(|w| w.1.id == id).map(|w| w.1.clone())
    }
    fn desktops(&self) -> Option<Desktops> {
        Some(Desktops {
            current: self.0.lock().unwrap().desk,
            names: vec!["One".into(), "Two".into()],
            own: None,
        })
    }
    fn desktop_of(&self, id: u64) -> Option<u32> {
        let state = self.0.lock().unwrap();
        state.windows.iter().find(|w| w.1.id == id).map(|w| w.0)
    }
    fn watch_desktops(&self, changed: Changed) {
        self.0.lock().unwrap().changed = Some(changed);
    }
    /// As Windows does it: nobody has the focus at first, then the window
    /// on top.
    fn switch_desktop(&self, desk: u32) {
        let mut state = self.0.lock().unwrap();
        state.desk = desk;
        state.focus = 0;
        let State { windows, later, .. } = &mut *state;
        for (_, w) in windows.iter_mut().filter(|w| w.0 == desk) {
            w.minimized &= !later.remove(&w.id);
        }
        if let Some(changed) = &state.changed {
            changed();
        }
    }
    fn focused(&self) -> Option<u64> {
        Some(self.0.lock().unwrap().focus).filter(|&w| w != 0)
    }
    fn pointer(&self) -> (i32, i32) {
        (640, 350)
    }
    fn capture(&self, _: Option<u64>, r: Rect) -> Option<Vec<u8>> {
        Some([19, 121, 212, 255].repeat((r.w * r.h) as usize))
    }
    fn act(&self, id: u64, a: Action) {
        let mut state = self.0.lock().unwrap();
        println!("  {id} {a:?}");
        let State {
            desk,
            focus,
            windows,
            later,
            acts,
            ..
        } = &mut *state;
        let (on, w) = windows.iter_mut().find(|w| w.1.id == id).unwrap();
        match a {
            Action::Focus => {
                assert_eq!(on, desk, "the user would be taken to that desktop");
                *focus = id;
            }
            Action::Show if on != desk => {
                later.insert(id);
            }
            Action::Minimize | Action::Show => {
                *acts += 1;
                w.minimized = matches!(a, Action::Minimize);
            }
            _ => (),
        }
    }
}
fn main() {
    let window = |(i, (desk, name)): (usize, &(u32, &str))| {
        let window = NativeWindow {
            id: i as u64 + 1,
            title: format!("{name} {i}"),
            app: name.to_string(),
            pid: i as u32 + 10,
            rect: Rect {
                x: 300 + 40 * i as i32,
                y: 120,
                w: 640,
                h: 400,
            },
            minimized: false,
            takes_focus: true,
            own: false,
        };
        (*desk, window)
    };
    let all = [
        (0, "Editor"),
        (0, "Editor"),
        (0, "Notes"),
        (0, "Mail"),
        (1, "Browser"),
        (1, "Terminal"),
    ];
    let host = Arc::new(Host(Mutex::new(State {
        desk: 0,
        focus: 3,
        windows: all.iter().enumerate().map(window).collect(),
        later: BTreeSet::new(),
        acts: 0,
        changed: None,
    })));
    let s = paw_xserver::start(host.clone()).unwrap();
    let events = s.host_events();
    let mut cmd = Command::new(std::env::var("XSTAGE_BIN").unwrap());
    cmd.env("DISPLAY", &s.env).env("XAUTHORITY", &s.xauthority);
    let mut child = cmd.spawn().unwrap();
    let mut mapped = vec![];
    let mut settle = |ms| {
        sleep(Duration::from_millis(ms));
        while let Ok(e) = events.try_recv() {
            if let HostEvent::Mapped(w) = e {
                mapped.push(w);
            }
        }
        mapped.clone()
    };
    let set = |ids: &[u64]| ids.iter().copied().collect::<BTreeSet<u64>>();
    let windows = settle(1500);
    assert_eq!(host.visible(), set(&[3]));
    // The first card is dragged onto the stage: one of its windows is with
    // the active one from now on, apart from the app's other.
    let mut cards: Vec<_> = (windows.iter())
        .filter_map(|&w| Some((s.toplevel(w)?, w)))
        .filter(|(top, _)| (top.width, top.height) == (186, 136))
        .collect();
    cards.sort_by_key(|(top, _)| top.y);
    assert_eq!(cards.len(), 2, "of {}", windows.len());
    let drag = |w| {
        s.pointer(w, Pointer::Press(1), 20, 100, 0);
        sleep(Duration::from_millis(100));
        s.pointer(w, Pointer::Release(1), 500, 100, 0);
    };
    drag(cards[0].1);
    settle(1200);
    let scene = host.visible();
    println!("scene {scene:?}");
    assert!(scene.len() == 2 && scene.contains(&3));
    assert!(!scene.is_superset(&set(&[1, 2])));
    // Large windows are what pictures fly in: on the screen or parked.
    let flies = || {
        (windows.iter())
            .filter_map(|&w| s.toplevel(w))
            .any(|top| top.width > 1000 && top.x == 0)
    };
    let active = host.focused();
    for round in 0..3 {
        println!("to the other desktop");
        host.switch_desktop(1);
        sleep(Duration::from_millis(250));
        host.0.lock().unwrap().focus = 6;
        settle(1250);
        assert_eq!(host.visible(), set(&[6]), "a scene of its own");
        println!("and back");
        host.switch_desktop(0);
        assert_eq!(host.visible(), set(&[1, 2, 3, 4]), "all are seen first");
        sleep(Duration::from_millis(250));
        assert_eq!(host.visible(), set(&[1, 2, 3, 4]));
        let top = host.on(true).last().unwrap().id;
        host.0.lock().unwrap().focus = top;
        let since = Instant::now();
        let mut flew = false;
        while since.elapsed() < Duration::from_millis(1200) {
            flew |= flies();
            sleep(Duration::from_millis(3));
        }
        assert_eq!(host.visible(), scene, "round {round}: the scene is whole");
        assert_eq!(host.focused(), active);
        assert!(flew, "the others fly to their cards");
    }
    // There and back at once, as when a desktop is made.
    let acts = host.0.lock().unwrap().acts;
    host.switch_desktop(1);
    sleep(Duration::from_millis(200));
    host.switch_desktop(0);
    host.0.lock().unwrap().focus = active.unwrap();
    settle(1200);
    assert_eq!(host.visible(), scene);
    assert_eq!(host.0.lock().unwrap().acts, acts, "nothing was touched");
    // Somebody goes there for a window of another scene.
    host.switch_desktop(1);
    settle(1500);
    let other = set(&[1, 2, 4]).difference(&scene).next().copied();
    {
        let mut state = host.0.lock().unwrap();
        state.changed.take().map(|changed| {
            state.desk = 0;
            state.focus = other.unwrap();
            let State { windows, later, .. } = &mut *state;
            for (_, w) in windows.iter_mut() {
                w.minimized &= !later.remove(&w.id);
            }
            drop(state);
            changed();
            host.0.lock().unwrap().changed = Some(changed);
        });
    }
    settle(1500);
    assert_eq!(host.focused(), other);
    assert!(host.visible().contains(&other.unwrap()) && !host.visible().contains(&3));
    // Windows minimized there fly to their cards too: they were seen open on
    // the way.
    host.switch_desktop(1);
    settle(1500);
    let minimize = |on| {
        let mut state = host.0.lock().unwrap();
        let State {
            windows,
            later,
            focus,
            ..
        } = &mut *state;
        later.clear();
        for (_, w) in windows.iter_mut().filter(|w| w.0 == 0) {
            w.minimized = on && Some(w.id) != other;
        }
        *focus = other.unwrap();
    };
    minimize(true);
    host.switch_desktop(0);
    host.0.lock().unwrap().focus = other.unwrap();
    let since = Instant::now();
    let mut flew = false;
    while since.elapsed() < Duration::from_millis(1200) {
        flew |= flies();
        sleep(Duration::from_millis(3));
    }
    assert!(flew, "minimized ones fly");
    minimize(false);
    settle(1500);
    assert!(cmd.arg("--quit").status().unwrap().success());
    assert!(child.wait().unwrap().success());
    assert_eq!(host.visible(), set(&[1, 2, 3, 4]));
    println!("PASS virtual desktops");
}
