# XStage

A standalone Rust experiment in porting [StageManager](https://github.com/tonyozr/StageManager) to X11. The same client runs against a Unix desktop or PawShell's embedded server. No changes to either upstream repository are required for the prototype.

## Run

Use an isolated session first. XStage minimizes other applications as soon as it starts. On Unix, start an EWMH window manager such as Openbox. On Windows, launch from PawShell with the native-window X server enabled, inheriting its DISPLAY and XAUTHORITY. Avoid running the original manager simultaneously.

```sh
cargo build --locked
cargo run --locked
```

With a separate terminal on the same display, use the built executable.

```sh
target/debug/xstage --status
target/debug/xstage --toggle
target/debug/xstage --quit
```

* First start defaults to Enabled. A plain second launch sends a toggle to the existing process. Duplicate launches in the first 15 seconds of the resident process are ignored. Explicit toggles and clicks are immediate.
* Left release on the tray icon toggles management. Its class stays XStage and the tooltip is exactly Enabled or Disabled. The icon is greyed out while disabled. Right click opens a minimal toggle and quit menu.
* A disabled process stays resident. The next fresh start remembers the last preference in `$XDG_STATE_HOME/xstage/enabled` (default `~/.local/state/xstage/enabled`) or `%LOCALAPPDATA%\xstage\enabled`. XSTAGE_STATE_DIR can override the base directory for tests.
* Click a thumbnail to switch groups. The selected preview expands along a short arc over 190 ms before the group is restored. Missing previews or bounds trigger immediate restoration. Drag a card more than 40 pixels to the right and past the strip to pull the last window into the current group. Middle-click a card to split the active window from its group. New windows join by WM_CLASS, preferring the active group.
* The six most recently used inactive scenes appear on the left, newest first. Minimize a window normally to send it to the top of the strip. Windows minimized together in one scan stay grouped. Click the card to bring them back.
* When a visible client overlaps the strip, the cards slide away. Move the pointer to the leftmost four pixels to reveal them. The strip stays open while hovering or dragging.
* Disable or quit normally to restore the windows minimized by XStage. Windows already minimized by the user stay minimized unless picked. A forced kill or server disconnect can leave windows minimized. Restore them from the task switcher.

## Design

Rust 2024, x11rb and ctrlc. The default build uses core X11 requests, ICCCM, EWMH and XEmbed. On Windows with PawShell, a [native helper](src/native.rs) retrieves app icons and temporarily suppresses DWM transitions for windows uniquely matched by PID and title. For the optional standard Composite experiment, run `cargo run --features composite`. This path tries NameWindowPixmap for existing redirected windows, with GetImage as fallback. It never takes compositor ownership or redirects the root.

* [Scene model](src/scenes.rs) tracks groups, transfers, active membership and windows minimized by the manager.
* [X11 transport](src/x.rs) reads the client list, WM_CLASS, active XID and window state. The embedded server identifies itself by the vendor string PawShell. There, UnmapWindow, MapWindow and SetInputFocus are translated to native actions. On Xorg we send WM_CHANGE_STATE / IconicState to the WM, map to restore and request _NET_ACTIVE_WINDOW to focus.
* [Presentation](src/ui.rs) uses core drawing operations, snapshots, 24 px app icons with a colored initial as fallback and curved card flights, staggered slides and hover highlighting. The same code runs for both targets.
* XStage uses only the display it is started on. In front of Xorg, PawShell's server gives it the native windows with their icons, pixels and restore geometry, so XStage needs no connection of its own to Xorg. This needs a PawShell server that passes `_NET_WM_ICON` and `_NET_WM_ICON_GEOMETRY` through.
* [Host animation hints](src/transition.rs) temporarily point _NET_WM_ICON_GEOMETRY at the selected preview during X11 restoration. Window managers may ignore this hint. A forced kill during a transition can leave a temporary hint or DWM setting in place.
* [Lifecycle](src/main.rs) owns a per-screen selection. Private XStage atom names carry control messages between two instances using the standard selection, property and ClientMessage mechanisms. The X server needs no XStage-specific code. WM_COMMAND contains the executable path alone for a normal relaunch.
* [Integration evidence and gaps](TESTING.md) covers the test matrix and upstream changes to consider.

## Scope

This is a feasibility prototype. It uses a single screen, a 250 ms client scan, up to six cards and a 24-bit TrueColor root with BGRX image storage. The group shows the last window's snapshot, application label and count. Labels use the class or instance, with title fallback for opaque IDs. Grouping still uses the original class. Screenshots remain in process memory. Labels use X11 ImageText16. Glyph coverage depends on the server font. Windows already minimized at startup may lack a snapshot. Hidden windows do not update live. Manual minimization uses a cached snapshot, which may be stale. Fully covered windows may appear black without a compositor. No GPUI, global input hook, desktop icon policy, live window animation, drag from a native title bar, session installer or multi-monitor layout yet.

For a closer visual match, keep a shared renderer for both platforms. A portable rasterizer such as tiny-skia with font shaping can draw identical frames into X11 images. GPUI is another option for a richer interface if native platform windows are acceptable. Avoid depending on the host's default native UI backend for a client that must always talk to DISPLAY.
