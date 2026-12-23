//! Windows the user drags by their title. The window manager moves them and
//! tells nobody, so it is seen from outside: a button is held, and a window
//! changes its place.
use crate::{Result, scenes::Id, x::X};
use std::time::{Duration, Instant};
use x11rb::protocol::xproto::*;

#[derive(Default)]
pub struct Carry {
    /// Where the scene's windows were when the button went down. None while
    /// it is up.
    start: Option<Vec<(Id, Rectangle)>>,
    /// The one that moves, and where it was.
    carried: Option<(Id, Rectangle)>,
    next: Option<Instant>,
    /// Where the button went down.
    pub pressed: (i16, i16),
}

pub struct Pointer {
    pub root_x: i16,
    pub root_y: i16,
    held: bool,
}

pub enum Step {
    Nothing,
    Carried,
    /// Let go, with where it was before.
    Dropped(Id, Rectangle),
}

/// Moved, not resized: that leaves one side where it was.
fn moved(from: Rectangle, to: Rectangle) -> bool {
    let right = |r: Rectangle| i32::from(r.x) + i32::from(r.width);
    from.x != to.x && right(from) != right(to)
}

impl Carry {
    /// The pointer, when it is time to look. `beside` is any window but the
    /// root, for which PawShell's server would also look up the child.
    pub fn pointer(&mut self, x: &X, beside: Id, now: Instant) -> Result<Option<Pointer>> {
        if self.start.is_none() && self.next.is_some_and(|next| now < next) {
            return Ok(None);
        }
        self.next = Some(now + Duration::from_millis(30));
        let p = x.c.query_pointer(beside)?.reply()?;
        Ok(Some(Pointer {
            root_x: p.root_x,
            root_y: p.root_y,
            held: p.mask.contains(KeyButMask::BUTTON1),
        }))
    }

    /// The button is down: something may be on its way.
    pub fn held(&self) -> bool {
        self.start.is_some()
    }

    /// Goes on with what the pointer does. `bounds` tells where a window on
    /// the screen is.
    pub fn step(
        &mut self,
        p: &Pointer,
        group: &[Id],
        bounds: impl Fn(Id) -> Option<Rectangle>,
    ) -> Step {
        let Some(start) = &self.start else {
            if p.held {
                self.pressed = (p.root_x, p.root_y);
                let place = |&id: &Id| Some((id, bounds(id)?));
                self.start = Some(group.iter().filter_map(place).collect());
            }
            return Step::Nothing;
        };
        if self.carried.is_none() {
            let gone =
                |&&(id, from): &&(Id, Rectangle)| bounds(id).is_some_and(|to| moved(from, to));
            self.carried = start.iter().find(gone).copied();
        }
        if p.held {
            return match self.carried {
                Some(_) => Step::Carried,
                None => Step::Nothing,
            };
        }
        self.start = None;
        match self.carried.take() {
            Some((id, from)) => Step::Dropped(id, from),
            None => Step::Nothing,
        }
    }
}

#[test]
fn a_drag_is_a_move_with_the_button_held() {
    let at = |x, width| Rectangle {
        x,
        y: 50,
        width,
        height: 100,
    };
    let p = |held| Pointer {
        root_x: 0,
        root_y: 0,
        held,
    };
    let mut c = Carry::default();
    // What it says, with the place a window dropped has left.
    let mut step = |held, second| {
        let step = c.step(&p(held), &[1, 2], |id| {
            Some(if id == 1 { at(500, 300) } else { second })
        });
        match step {
            Step::Nothing => "nothing".to_owned(),
            Step::Carried => "carried".to_owned(),
            Step::Dropped(id, r) => format!("dropped {id} from {}", r.x),
        }
    };
    // Moved by itself, or by a program.
    assert_eq!(step(false, at(300, 200)), "nothing");
    assert_eq!(step(false, at(200, 200)), "nothing");
    assert_eq!(step(true, at(200, 200)), "nothing");
    assert_eq!(step(true, at(200, 200)), "nothing");
    assert_eq!(step(true, at(20, 200)), "carried");
    assert_eq!(step(false, at(10, 200)), "dropped 2 from 200");
    assert_eq!(step(false, at(10, 200)), "nothing");
    // Resized by the left side.
    assert_eq!(step(true, at(200, 200)), "nothing");
    assert_eq!(step(true, at(100, 300)), "nothing");
    assert_eq!(step(false, at(100, 300)), "nothing");
    // Dragged and let go between two looks.
    assert_eq!(step(true, at(200, 200)), "nothing");
    assert_eq!(step(false, at(10, 200)), "dropped 2 from 200");
}
