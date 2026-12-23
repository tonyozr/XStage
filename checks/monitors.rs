// Two monitors: a stage of its own on each. Run as an example of a headless
// copy of paw-xserver, see TESTING.md.
use paw_xserver::{HostEvent, Pointer, native::*};
use std::{
    collections::BTreeSet,
    process::Command,
    sync::{Arc, Mutex},
    thread::sleep,
    time::Duration,
};

struct State {
    windows: Vec<NativeWindow>,
    focus: u64,
    pointer: (i32, i32),
    held: bool,
    /// The second monitor is there.
    two: bool,
}
struct Host(Mutex<State>);
impl Host {
    fn visible(&self) -> BTreeSet<u64> {
        let state = self.0.lock().unwrap();
        (state.windows.iter().filter(|w| !w.minimized))
            .map(|w| w.id)
            .collect()
    }
}
impl Native for Host {
    /// The second one is left of the first, so all has other coordinates in
    /// X, whose begin at 0.
    fn screen(&self) -> Rect {
        let two = self.0.lock().unwrap().two;
        Rect {
            x: if two { -1000 } else { 0 },
            y: 0,
            w: if two { 2440 } else { 1440 },
            h: 900,
        }
    }
    fn monitors(&self) -> Vec<Rect> {
        let mut all = vec![Rect {
            x: 0,
            y: 0,
            w: 1440,
            h: 900,
        }];
        if self.0.lock().unwrap().two {
            all.push(Rect {
                x: -1000,
                y: 0,
                w: 1000,
                h: 800,
            });
        }
        all
    }
    fn windows(&self) -> Vec<NativeWindow> {
        self.0.lock().unwrap().windows.clone()
    }
    fn focused(&self) -> Option<u64> {
        Some(self.0.lock().unwrap().focus)
    }
    fn pointer(&self) -> (i32, i32) {
        self.0.lock().unwrap().pointer
    }
    fn buttons(&self) -> u16 {
        u16::from(self.0.lock().unwrap().held) << 8
    }
    fn capture(&self, _: Option<u64>, r: Rect) -> Option<Vec<u8>> {
        Some([19, 121, 212, 255].repeat((r.w * r.h) as usize))
    }
    fn act(&self, id: u64, a: Action) {
        println!("  {id} {a:?}");
        let mut state = self.0.lock().unwrap();
        let w = state.windows.iter_mut().find(|w| w.id == id).unwrap();
        match a {
            Action::Minimize => w.minimized = true,
            Action::Show => w.minimized = false,
            Action::Focus => state.focus = id,
            _ => (),
        }
    }
}
fn main() {
    let window = |id: u64, x: i32| NativeWindow {
        id,
        title: format!("Window {id}"),
        app: format!("App{id}"),
        pid: id as u32,
        rect: Rect {
            x,
            y: 120,
            w: 500,
            h: 400,
        },
        minimized: false,
        takes_focus: true,
        own: false,
    };
    // 1 to 3 on the first, 4 and 5 on the other. The last one is on top.
    let places = [300, 340, 380, -700, -660];
    let windows = (places.iter().enumerate()).map(|(i, &x)| window(i as u64 + 1, x));
    let host = Arc::new(Host(Mutex::new(State {
        windows: windows.collect(),
        focus: 3,
        pointer: (700, 350),
        held: false,
        two: true,
    })));
    let s = paw_xserver::start(host.clone()).unwrap();
    let events = s.host_events();
    let mut cmd = Command::new(std::env::var("XSTAGE_BIN").unwrap());
    cmd.env("DISPLAY", &s.env).env("XAUTHORITY", &s.xauthority);
    let mut child = cmd.spawn().unwrap();
    let mut mapped = vec![];
    let mut icons = BTreeSet::new();
    // The cards at the left edge of each monitor, once all is still.
    let mut cards = |ms| {
        sleep(Duration::from_millis(ms));
        while let Ok(e) = events.try_recv() {
            match e {
                HostEvent::Mapped(w) => mapped.push(w),
                HostEvent::Tray(w) => {
                    icons.insert(w);
                }
                _ => {}
            }
        }
        assert_eq!(icons.len(), 1, "one tray icon for all");
        let at = |x: i32| {
            let mut all: Vec<_> = (mapped.iter())
                .filter_map(|&w| Some((s.toplevel(w)?, w)))
                .filter(|(t, _)| (t.width, t.height) == (186, 136) && i32::from(t.x) == x)
                .collect();
            all.sort_by_key(|(t, _)| t.y);
            all.into_iter().map(|(_, w)| w).collect::<Vec<_>>()
        };
        // In X all begins at the leftmost monitor.
        let left = host.screen().x;
        [at(-left), at(-1000 - left)]
    };
    let set = |ids: &[u64]| ids.iter().copied().collect::<BTreeSet<u64>>();
    let [first, second] = cards(2500);
    println!("cards: {} and {}", first.len(), second.len());
    // The other monitor's top window stays, though it has not the keyboard.
    assert_eq!(host.visible(), set(&[3, 5]));
    assert_eq!((first.len(), second.len()), (2, 1));
    assert_eq!(host.focused(), Some(3));
    // A card there changes the scene there only.
    s.pointer(second[0], Pointer::Press(1), 80, 80, 0);
    s.pointer(second[0], Pointer::Release(1), 80, 80, 0);
    let [first, second] = cards(1500);
    assert_eq!(host.visible(), set(&[3, 4]));
    assert_eq!((first.len(), second.len()), (2, 1));
    assert_eq!(host.focused(), Some(4));
    // Dragged over to the other monitor: once let go it is in a scene there.
    {
        let mut state = host.0.lock().unwrap();
        state.focus = 3;
        state.held = true;
    }
    sleep(Duration::from_millis(200));
    host.0.lock().unwrap().windows[2].rect.x = -600;
    host.0.lock().unwrap().pointer = (-300, 350);
    cards(700);
    assert_eq!(host.visible(), set(&[3, 4]), "still held");
    host.0.lock().unwrap().held = false;
    let [first, second] = cards(1500);
    println!("cards: {} and {}", first.len(), second.len());
    assert_eq!(host.visible(), set(&[3]));
    assert_eq!((first.len(), second.len()), (2, 2));
    // The monitor goes, and its windows are moved to the one left.
    {
        let mut state = host.0.lock().unwrap();
        state.two = false;
        for w in &mut state.windows {
            w.rect.x = w.rect.x.max(200);
        }
    }
    let [first, second] = cards(4000);
    println!("cards: {} and {}", first.len(), second.len());
    assert_eq!(host.visible(), set(&[3]));
    assert_eq!((first.len(), second.len()), (4, 0));
    assert!(cmd.arg("--quit").status().unwrap().success());
    assert!(child.wait().unwrap().success());
    assert_eq!(host.visible(), set(&[1, 2, 3, 4, 5]));
    println!("PASS monitors");
}
