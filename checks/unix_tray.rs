// Run from the paw-x11 crate on an empty X display.
use paw_core::{ShellEvent, TrayClick};
use paw_x11::dockapps::tray;
use std::{
    process::Command,
    thread::sleep,
    time::{Duration, Instant},
};
fn main() {
    let (tx, rx) = async_channel::unbounded();
    tray::start(None, tx).unwrap();
    let exe = std::env::var("XSTAGE_BIN").unwrap();
    let mut child = Command::new(&exe).spawn().unwrap();
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < Duration::from_secs(5), "No icon");
        if let Ok(ShellEvent::TrayUpserted(item)) = rx.try_recv() {
            println!(
                "key={} title={} tooltip={} command={:?}",
                item.key, item.app, item.tooltip, item.command
            );
            assert_eq!(item.app, "XStage");
            assert_eq!(item.command.unwrap(), [exe.clone()]);
            assert!(item.icon.is_some());
            for want in ["Disabled", "Enabled"] {
                tray::click(item.id as u32, TrayClick::Primary);
                sleep(Duration::from_millis(450));
                let result = Command::new(&exe).arg("--status").output().unwrap();
                assert_eq!(String::from_utf8_lossy(&result.stdout).trim(), want);
            }
            break;
        }
        sleep(Duration::from_millis(10));
    }
    assert!(Command::new(&exe).arg("--quit").status().unwrap().success());
    assert!(child.wait().unwrap().success());
    println!("PASS paw-x11 host and both clicks");
}
