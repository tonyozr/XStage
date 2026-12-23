# Testing

XStage minimizes the windows of the desktop it runs on, so run it for tests on a
display of its own.

## Checks

```sh
cargo fmt --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked
```

The unit tests cover the geometry and timing of flights, picture scaling, card
outlines, application labels, icon parsing, the accent colour, the relaunch interval and the scene
model: order, grouping, moves, the six-card limit and which windows XStage has
minimized.

### On Openbox

`python3 tests/openbox.py` needs python-xlib and an empty, disposable Openbox
session. It opens three windows and a small tray, and drives a debug build with
XTEST through switching, moving windows, dragging them onto the cards, minimizing, hiding and revealing the
cards, a second start, the saved state, toggling and restoration on quit. It
takes about 20 seconds.

- `XSTAGE_BIN`: absolute path of another executable to test.
- `EXPECT_OCCLUDED=1`: require a correct picture of a fully covered window. Use
  it with a compositor.

### With PawShell's modules

The files in `checks` are examples to be copied into a scratch copy of
[PawShell](https://github.com/tonyozr/PawShell). All need `XSTAGE_BIN` and
`XSTAGE_STATE_DIR`, the latter a fresh temporary directory.

- `checks/unix_tray.rs` goes to `crates/paw-x11/examples`. Run
  `cargo run -p paw-x11 --example unix_tray` on an isolated Xorg display with no
  other system tray. It toggles XStage through PawShell's tray.
- `checks/paw_host.rs` goes to `crates/paw-xserver/examples`. Run
  `cargo run -p paw-xserver --example paw_host` with a disposable `HOME` and
  `XAUTHORITY`. It runs XStage against the real server with two mock windows.
- `checks/desktops.rs` goes there too and runs the same way, as `desktops`. Two
  virtual desktops with mock windows: scenes are whole after going there and
  back, windows are seen before they fly to their cards, a short visit touches
  nothing.
- `checks/monitors.rs`, likewise, as `monitors`. Two monitors with mock windows:
  each has a scene of its own, a window dragged over joins one there, and a
  monitor that goes leaves its windows to the other.

## What has been tested

**Linux x86-64**, Xorg 21.1.16 with a dummy screen of 1364 × 1024 and Openbox
3.6.1, on 2026-12-20. Switching, moving windows, toggling and restoration passed
in all four set-ups:

| Server | Build | Picture of a fully covered window |
| --- | --- | --- |
| No Composite and Damage, no picom | default | black |
| Composite, no picom | `composite` | black |
| picom 12.5 | default | correct |
| picom 12.5 | `composite` | correct |

The cards and flights have been redrawn since, and windows that take no focus
are now left alone. This has not been run on Xorg yet.

**Windows 11** with PawShell's server at 5120 × 1440 and 96 dpi, on 2026-12-21:
the look of the cards, a switch by click, the flights in both directions and
restoration on quit. The animation drew a frame every 4.1 ms at 239 Hz.

**FreeBSD x86-64**: an early version passed `cargo check`. It has not been run.

## References

- [X11 System Tray Protocol](https://specifications.freedesktop.org/systemtray/latest/docking.html)
- [EWMH root messages](https://specifications.freedesktop.org/wm/latest/ar01s03.html)
- [ICCCM window states](https://www.x.org/docs/ICCCM/icccm.pdf)
- [Limits of GetImage](https://manpages.debian.org/testing/libx11-doc/XGetImage.3.en.html)
- [Lifetime of Composite pixmaps](https://man.archlinux.org/man/XCompositeNameWindowPixmap.3.en)
