// Run as an example of a headless copy of paw-xserver, see TESTING.md.
use paw_xserver::{HostEvent, Pointer, native::*};
use std::{
    process::Command,
    sync::{Arc, Mutex},
    thread::sleep,
    time::{Duration, Instant},
};

struct Desktop(Mutex<(u64, Vec<NativeWindow>)>);
impl Native for Desktop {
    fn screen(&self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            w: 1440,
            h: 900,
        }
    }
    fn windows(&self) -> Vec<NativeWindow> {
        self.0.lock().unwrap().1.clone()
    }
    fn focused(&self) -> Option<u64> {
        Some(self.0.lock().unwrap().0)
    }
    fn pointer(&self) -> (i32, i32) {
        (640, 350)
    }
    fn capture(&self, _: Option<u64>, r: Rect) -> Option<Vec<u8>> {
        Some([19, 121, 212, 255].repeat((r.w * r.h) as usize))
    }
    fn act(&self, id: u64, a: Action) {
        let mut state = self.0.lock().unwrap();
        println!("native {id} {a:?}");
        match a {
            Action::Focus => state.0 = id,
            Action::Minimize | Action::Show => {
                state.1.iter_mut().find(|w| w.id == id).unwrap().minimized =
                    matches!(a, Action::Minimize)
            }
            _ => (),
        }
    }
}
fn main() {
    let host = Arc::new(Desktop(Mutex::new((
        2,
        ["Editor", "Notes"]
            .iter()
            .enumerate()
            .map(|(i, name)| NativeWindow {
                id: i as u64 + 1,
                title: name.to_string(),
                app: name.to_string(),
                pid: i as u32 + 10,
                rect: Rect {
                    x: 200,
                    y: 120,
                    w: 640,
                    h: 400,
                },
                minimized: false,
                takes_focus: true,
                own: false,
            })
            .collect(),
    ))));
    let s = paw_xserver::start(host.clone()).unwrap();
    let events = s.host_events();
    let mut cmd = Command::new(std::env::var("XSTAGE_BIN").unwrap());
    cmd.env("DISPLAY", &s.env).env("XAUTHORITY", &s.xauthority);
    let mut child = cmd.spawn().unwrap();
    let start = Instant::now();
    let (mut icon, mut card) = (0, 0);
    while start.elapsed() < Duration::from_secs(5) {
        if let Ok(e) = events.try_recv() {
            match e {
                HostEvent::Tray(w) => icon = w,
                // Not the ones pictures fly in.
                HostEvent::Mapped(w) if s.toplevel(w).is_some_and(|t| t.width == 186) => card = w,
                _ => {}
            }
        } else {
            sleep(Duration::from_millis(10));
        }
        if icon != 0 && card != 0 {
            break;
        }
    }
    assert!(
        icon != 0 && card != 0,
        "no XEmbed icon or preview: {icon}, {card}"
    );
    let settle = || sleep(Duration::from_millis(550));
    settle();
    let meta = s.tray_app(icon).unwrap();
    println!("{meta:?}");
    assert_eq!(meta.class, "XStage");
    assert_eq!(meta.tooltip, "Enabled");
    assert_eq!(meta.command.len(), 1);
    let pixels = s.tray_image(icon).unwrap().2;
    assert!(host.windows()[0].minimized);
    let click = |w| {
        for action in [
            Pointer::Move,
            Pointer::Press(1),
            Pointer::Release(1),
            Pointer::Leave,
        ] {
            s.pointer(w, action, 16, 16, 0);
        }
        settle();
    };
    click(card);
    assert_eq!(host.focused(), Some(1));
    assert!(host.windows()[1].minimized);
    click(icon);
    assert_eq!(s.tray_app(icon).unwrap().tooltip, "Disabled");
    assert_ne!(pixels, s.tray_image(icon).unwrap().2);
    assert!(!host.windows().iter().any(|w| w.minimized));
    assert!(cmd.status().unwrap().success());
    settle();
    assert_eq!(s.tray_app(icon).unwrap().tooltip, "Disabled");
    click(icon);
    assert_eq!(s.tray_app(icon).unwrap().tooltip, "Enabled");
    assert!(cmd.arg("--quit").status().unwrap().success());
    assert!(child.wait().unwrap().success());
    assert!(!host.windows().iter().any(|w| w.minimized));
    println!("PASS paw-xserver protocol + simulated native windows");
}
