# XStage

A stage manager for X11, written in Rust. It keeps the windows you work with on
the screen and puts the rest aside as cards at the left edge. Click a card, and
its windows fly to their places while the ones they replace fly to a card of
their own.

XStage is one small program without a toolkit. It speaks the standard X11
protocols (ICCCM, EWMH, XEmbed), so it runs next to an ordinary window manager.
It also runs on Windows, on the X server built into
[PawShell](https://github.com/tonyozr/PawShell), where it manages native
windows and those of X applications alike.

## Features

- **Scenes**: windows are grouped by application. Windows can be moved into the
  current scene, dragged back onto the cards or split off into their own.
- **Virtual desktops**: each has scenes of its own, remembered while XStage runs.
  On the way back all windows are seen for a moment, then those of the other
  scenes fly to their cards, behind the active window.
- **Cards**: the six most recently used scenes, newest first, each with a
  picture of its window and the icons of its applications.
- **Animations on the server**: pictures of windows stay in the X server.
  RENDER scales and fades them and Present paces the frames, at the display's
  rate.
- **Out of the way**: the cards slide off when a window needs their place, and
  come back when the pointer touches the edge of the screen.
- **Your accent colour** frames the card under the pointer, on PawShell. It
  follows a change within a second.
- **A tray icon** to turn it on and off. The last choice is remembered.
- **Your windows come back**: turning XStage off or quitting restores what it
  minimized.

## Requirements

- Rust: the toolchain pinned in `rust-toolchain.toml`, which rustup installs by
  itself.
- **On Unix**: an X server and an EWMH window manager such as Openbox. A
  compositor such as picom is recommended. Without one the cards have no
  shadows and pictures of covered windows may be black.
- **On Windows**: PawShell newer than v0.2.2, with its X server on
  (`server = "auto"`, the default on Windows). Until the next release that means
  a build of its `main` branch. Dragging windows onto the cards needs a server
  that tells of buttons held over native windows in QueryPointer.

XStage uses SHAPE, RENDER and Present where the server has them and works
without. Scenes then switch without animation.

## Install

```sh
git clone https://github.com/tonyozr/XStage
cd XStage
cargo build --release --locked
```

The program is `target/release/xstage`. Start it from your desktop session, on
Windows from PawShell, so that it inherits `DISPLAY` and `XAUTHORITY`.

XStage takes over at once: every window outside the current scene is minimized.
Do not run it together with another stage manager.

## Use

| Action | Result |
| --- | --- |
| Click a card | Switch to that scene |
| Drag a card into the screen | Bring its last window into the current scene |
| Drag a window by its title onto a card | Move it to that scene |
| Drag a window by its title beside the cards | Put it back as a scene of its own |
| Middle-click a card | Split the active window from its scene |
| Minimize a window | It becomes the first card |
| Move the pointer to the left edge | Show the cards while a window covers their place |
| Click the tray icon | Turn XStage on or off |
| Right-click the tray icon | Menu with toggle and quit |

A new window joins the scene of its application, the current one first.

### Command line

```sh
xstage            # start, or toggle the one that is running
xstage --toggle   # toggle
xstage --status   # print whether it is enabled
xstage --quit     # restore the windows and quit
```

A second plain start is ignored during the first 15 seconds, so that a session
that starts XStage twice does not turn it off.

The last choice is kept in `$XDG_STATE_HOME/xstage/enabled` (by default
`~/.local/state/xstage/enabled`), on Windows in `%LOCALAPPDATA%\xstage\enabled`.
`XSTAGE_STATE_DIR` overrides the base directory.

## Limits

- XStage is made for a single monitor. With several, each has scenes and cards of
  its own, at its left edge. This has got little testing.
- Beside another monitor on the left, cards appear and disappear at once instead
  of sliding.
- The screen has to be 24-bit TrueColor.
- Pictures on cards are not live. They are taken when a window appears, when it
  becomes active and before it is minimized.
- A window that was minimized before XStage started may have no picture until it
  is shown.
- If XStage is killed or loses the server, windows can stay minimized. Restore
  them from the task switcher.

## How it works

| Source | What it does |
| --- | --- |
| [`lib.rs`](src/lib.rs) | Event loop, the single instance per screen, commands between instances |
| [`scenes.rs`](src/scenes.rs) | Scenes: groups, moves, and which windows XStage has minimized |
| [`x.rs`](src/x.rs) | The X11 side: window list, properties, minimize, restore, focus |
| [`carry.rs`](src/carry.rs) | Windows dragged by their title, seen from the pointer and their places |
| [`ui.rs`](src/ui.rs) | Cards, tray icon and menu, drawn with core requests |
| [`shot.rs`](src/shot.rs), [`picture.rs`](src/picture.rs) | Pictures of windows, in the server or scaled here without RENDER |
| [`reveal.rs`](src/reveal.rs), [`transition.rs`](src/transition.rs) | The flights, and hints for the window manager's own animation |
| [`accent.rs`](src/accent.rs) | The accent colour, from XSETTINGS (`Paw/AccentColor`) |
| [`icon.rs`](src/icon.rs), [`native.rs`](src/native.rs) | Application icons, and the few Win32 calls used on Windows |

Windows are minimized with `WM_CHANGE_STATE` and restored by mapping them, on
every server. Windows that take no input focus, such as on-screen keyboards, are
left alone. The X server needs no code specific to XStage.

`cargo build --features composite` reads the backing pixmaps of windows on
servers with the Composite extension and falls back to `GetImage`. It never
redirects windows by itself.

[TESTING.md](TESTING.md) tells how to run the tests and what they have covered.

## Credits

XStage began as a port of
[StageManager](https://github.com/awaescher/StageManager), a stage manager for
Windows by Andreas Wäscher, by way of
[a fork of it](https://github.com/tonyozr/StageManager). The scene model, the
measures of the cards and the feel of the animations come from there. The idea
itself is Apple's
[Stage Manager](https://support.apple.com/en-us/HT213315) in macOS. XStage is
not affiliated with Apple.

## License

[MIT](LICENSE)
