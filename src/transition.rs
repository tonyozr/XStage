//! Scope host animation hints to a single restore or minimize operation.
use crate::{scenes::Id, x::X};
use std::time::{Duration, Instant};
use x11rb::{connection::Connection, protocol::xproto::*, wrapper::ConnectionExt as _};

struct Hint {
    id: Id,
    old: Vec<u32>,
    stage: [u32; 4],
}
#[derive(Default)]
pub struct Transitions {
    hints: Vec<(Instant, Hint)>,
    #[cfg(windows)]
    native: Vec<(Instant, Id, crate::native::Suppressed)>,
}

impl Transitions {
    pub fn prepare(&mut self, x: &X, id: Id, origin: Option<Rectangle>) {
        let until = Instant::now() + Duration::from_millis(250);
        #[cfg(windows)]
        if x.paw {
            // The one before would end this one early.
            self.native.retain(|(_, of, _)| *of != id);
            if let Some(guard) = crate::native::Suppressed::new(x, id) {
                self.native.push((until, id, guard));
            }
            return;
        }
        let Some(r) = origin else { return };
        let atom = x.a._NET_WM_ICON_GEOMETRY;
        let Ok(old) = x.values(id, atom) else { return };
        if !old.is_empty() && old.len() != 4 {
            return;
        }
        let stage = [r.x as u32, r.y as u32, r.width.into(), r.height.into()];
        if x.c
            .change_property32(PropMode::REPLACE, id, atom, AtomEnum::CARDINAL, &stage)
            .is_ok()
        {
            let _ =
                x.c.get_input_focus()
                    .ok()
                    .and_then(|cookie| cookie.reply().ok());
            // Rapid switches may reuse a window before its timer expires.
            if let Some((deadline, hint)) = self.hints.iter_mut().find(|(_, h)| h.id == id) {
                if old != hint.stage {
                    hint.old = old;
                }
                hint.stage = stage;
                *deadline = until;
            } else {
                self.hints.push((until, Hint { id, old, stage }));
            }
        }
    }

    pub fn cleanup(&mut self, x: &X, all: bool) {
        let now = Instant::now();
        #[cfg(windows)]
        {
            let before = self.native.len();
            self.native.retain(|(until, ..)| !all && *until > now);
            if self.native.len() != before {
                // Two may be about the same window, see `Suppressed`.
                self.native.iter().for_each(|(.., guard)| guard.set(true));
            }
        }
        if self.hints.is_empty() {
            return;
        }
        self.hints.retain(|(until, h)| {
            if !all && *until > now {
                return true;
            }
            let atom = x.a._NET_WM_ICON_GEOMETRY;
            // Do not undo a new position published by the taskbar.
            if x.values(h.id, atom).is_ok_and(|v| v == h.stage) {
                if h.old.is_empty() {
                    let _ = x.c.delete_property(h.id, atom);
                } else {
                    let _ = x.c.change_property32(
                        PropMode::REPLACE,
                        h.id,
                        atom,
                        AtomEnum::CARDINAL,
                        &h.old,
                    );
                }
            }
            false
        });
        let _ = x.c.flush();
    }
}
