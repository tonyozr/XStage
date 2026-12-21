# XStage compatibility notes

Reference revisions inspected on 2026-12-20

* [StageManager 611951b](https://github.com/tonyozr/StageManager/tree/611951b626fad3f2d3548f9562da1f409b7aabaa) — App.xaml.cs, MainWindow.xaml.cs, MainWindow.Animations.cs and SceneManager.cs.
* [PawShell df58824](https://github.com/tonyozr/PawShell/tree/df5882404f60b4aa9fa1f87a1ad65229d0667f6f) — packaging/pawshell-session, packaging/openbox/rc.xml, packaging/picom.conf, paw-win32, paw-shell, paw-x11 and paw-xserver.

## Results

Linux x86-64, Rust 1.100.1, Xorg 21.1.16 dummy screen at 1364 × 1024, Openbox 3.6.1 with the PawShell rc.xml and fallback Clearlooks theme. Where present, picom 12.5 used the PawShell config, XRender and --no-use-damage. No full PawShell desktop was running. The Openbox fixture used a small test tray. The two real PawShell tray modules were exercised separately.

| Server | XStage build | Toggling, switching, pull, restore | Center pixel of fully covered purple window |
| --- | --- | --- | --- |
| Composite and Damage disabled, no picom | default | pass | black |
| Composite available, no picom | composite | pass | black |
| picom running | default | pass | correct purple |
| picom running | composite | pass | correct purple |

The two synthetic application colors were #4583ca and #72549c. The unobscured preview and both app icons matched in all four cases. Browser was placed directly above Console. The test samples one pixel in each image. These checks do not prove whole-frame accuracy, accelerated surface capture or live updates. The optional build permits fallback and the test does not assert which request supplied the pixels.

The table predates the redrawn cards (32-bit windows, shadows, flights in both directions). Those were checked on Windows 11 against PawShell's running server on 2026-12-21, at 5120 × 1440 and 96 dpi: look of the cards, a switch by click, both flights and restoration on quit. The flights by RENDER and Present were checked the same day against PawShell's `pawx`: a scene of two windows against one, a frame every 4.1 ms at 239 Hz, no frame without the outgoing windows, no window left in another state. They have not been run on Xorg. The Openbox test was adapted to them but not run again.

### How to repeat

Run `cargo test`, `cargo clippy --all-targets --all-features -- -D warnings` and `cargo build --locked`. The ten unit tests cover flight geometry and timing, picture scaling, card outlines, application labels, native minimization, recent scene ordering, ownership of minimized windows, grouping and reassignment, the six-card limit, icon parsing and the relaunch interval.

Run `python3 tests/openbox.py` in a disposable, empty Openbox session with python-xlib installed. XTEST generates pointer input in the test only. The test starts its own XEmbed tray, creates three clients, checks the initial state, immediate duplicate launch, both tray transitions, card click, legacy WM_HINTS icons, preview expansion, temporary Stage coordinates, dock hint restoration and overlay cleanup with unchanged client sizes, pull into current scene, native minimize and restore from the first card, overlap hiding and edge reveal, relaunch after 15 seconds, persisted Disabled state, immediate toggle and restoration on quit. Allow about 20 seconds. Set EXPECT_OCCLUDED=1 to require the purple sample. Set XSTAGE_BIN to an absolute executable path to override target/debug/xstage.

For the other build use `cargo build --locked --features composite`. Disable Composite and Damage via Xorg server options for the first row. Merely stopping picom leaves the server extensions available.

### PawShell integration fixtures

The Rust files in checks are separate examples for a scratch copy of the referenced PawShell sources. They are outside the XStage dependency graph. Each expects XSTAGE_BIN to point to XStage and XSTAGE_STATE_DIR to be a fresh temporary directory.

* Copy checks/unix_tray.rs to crates/paw-x11/examples/unix_tray.rs. Run `cargo run -p paw-x11 --example unix_tray` on an isolated Xorg display with the extensions required by that host and no other owner of the system tray. The real host emitted the XEmbed key, command and image. Two primary clicks disabled and re-enabled XStage. Observed app and tooltip were both XStage.
* Copy checks/paw_host.rs to crates/paw-xserver/examples/paw_host.rs. Run `cargo run -p paw-xserver --example paw_host` with a disposable HOME and XAUTHORITY. For our headless build, the scratch workspace contained paw-core, paw-x11 and paw-xserver, omitted the GPUI UI module and its dependencies, and selected the loopback TCP listener instead of the Unix socket. The real request dispatcher, tray and authentication code ran against a two-window mock implementing Native. The server observed XStage, Enabled, Disabled, a changing tray image and a normal relaunch command. The mock received Minimize, Show and Focus. Both host fixtures passed.

Windows x86-64 was cross-compiled on Linux using Rust's GNU target and Zig as linker. FreeBSD x86-64 passed cargo check only. No native Windows or FreeBSD session, actual HWND, DWM capture, GPUI host animation or Windows focus policy was tested.

## What to fix or verify upstream

1. **Unix tray details.** In crates/paw-x11/src/dockapps/tray.rs the host currently uses the class as the tooltip. Read _NET_WM_NAME with WM_NAME fallback and refresh on PropertyNotify. Keep the stable class and command. In paw-shell/src/control.rs the tile detail uses the first nonempty tooltip line different from the app name. Win32 supplies NIF_TIP separately from the executable display name. The embedded XEmbed implementation already reads the title properties.
2. **Native window icons.** The server receives _NET_WM_ICON from X clients. The native window property generator in paw-xserver/src/server.rs does not supply it for Win32 windows. Provide the standard EWMH ARGB array, with native window or executable fallback. Do not invent a private icon protocol.
3. **Window management requests.** The root advertises _NET_ACTIVE_WINDOW. SendEvent dispatches messages to X clients and does not implement a WM for native handles. Accept _NET_ACTIVE_WINDOW and WM_CHANGE_STATE/IconicState for native targets so a generic pager can use the same path as Openbox. Today the native path uses the core requests understood by PawShell. Do not apply UnmapWindow directly to arbitrary managed Xorg clients.
4. **Notifications.** Root properties are synthesized from the native desktop. Verify the WinEvent to PropertyNotify bridge for list, stacking, focus and hidden-state changes before replacing polling. Check GetGeometry and ConfigureWindow during a 350 ms popup animation, whether showing the popup changes foreground, and teardown when a tray owner is replaced.
5. **Preview quality.** Native GetImage uses PrintWindow. Test covered windows, minimized GPU apps, protected content and hung applications. Do not block the main loop on large or stalled captures in production. A 5120 × 1440 32-bit transfer is about 28 MiB. Cache the last good frame before minimizing and cap concurrency. Core X11 cannot guarantee valid occluded pixels. A named pixmap can survive unmap but must be reacquired after remap or resize. It cannot force a minimized client to repaint.
6. **Single instance.** Selection ownership is per X screen. Xorg serializes the initial claim with GrabServer. PawShell uses a checked selection claim. Test simultaneous first launches on Windows separately. A normal sequential duplicate is covered. Saved state belongs to XStage and never modifies the original registry entry.

## References

* [X11 System Tray Protocol](https://specifications.freedesktop.org/systemtray/latest/docking.html)
* [EWMH root messages](https://specifications.freedesktop.org/wm/latest/ar01s03.html)
* [ICCCM window states](https://www.x.org/docs/ICCCM/icccm.pdf)
* [GetImage limits](https://manpages.debian.org/testing/libx11-doc/XGetImage.3.en.html)
* [Composite pixmap lifetime](https://man.archlinux.org/man/XCompositeNameWindowPixmap.3.en)
