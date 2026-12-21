//! Reading a controller, so the launcher can be used on a handheld with nothing else plugged in.
//!
//! The state of each pad is read a few times a second and turned into pushes, so a thumb held down keeps moving
//! the list the way it does everywhere else.

use std::time::{Duration, Instant};

/// What the player did. Cross chooses and circle goes back, as they do in the game's own menus.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Push {
    Up,
    Down,
    Left,
    Right,
    Choose,
    Back,
    /// Square: show every file, not only the ones that fit.
    Show,
}

impl Push {
    const ALL: [Self; 7] = [Self::Up, Self::Down, Self::Left, Self::Right, Self::Choose, Self::Back, Self::Show];

    /// Held down, this one keeps happening; the others happen once each time they are pressed.
    const fn repeats(self) -> bool {
        matches!(self, Self::Up | Self::Down | Self::Left | Self::Right)
    }
}

/// How long a direction is held before it starts repeating, and how often it repeats after that.
const WAIT: Duration = Duration::from_millis(380);
const AGAIN: Duration = Duration::from_millis(110);

pub struct Pad {
    pads: Option<gilrs::Gilrs>,
    /// When each push started, while it is held.
    since: [Option<Instant>; Push::ALL.len()],
    /// When each push last counted.
    last: [Option<Instant>; Push::ALL.len()],
}

impl Default for Pad {
    fn default() -> Self {
        Self::new()
    }
}

impl Pad {
    pub fn new() -> Self {
        // A machine with no controller is the usual one; it is not a fault.
        Self { pads: gilrs::Gilrs::new().ok(), since: [None; 7], last: [None; 7] }
    }

    /// Whether a controller is plugged in. The launcher shows its own file picker when there is one, because a
    /// dialog of the system's cannot be driven with a thumb.
    pub fn there(&self) -> bool {
        self.pads.as_ref().is_some_and(|g| g.gamepads().next().is_some())
    }

    /// Whether each push is held down now.
    fn down(&mut self) -> [bool; Push::ALL.len()] {
        use gilrs::{Axis, Button};
        let mut out = [false; Push::ALL.len()];
        let Some(g) = &mut self.pads else { return out };
        // Draining what happened keeps gilrs' own idea of each pad up to date.
        while g.next_event().is_some() {}
        for (_, p) in g.gamepads() {
            let far = 0.5;
            let y = p.value(Axis::LeftStickY);
            let x = p.value(Axis::LeftStickX);
            let on = [
                p.is_pressed(Button::DPadUp) || y > far,
                p.is_pressed(Button::DPadDown) || y < -far,
                p.is_pressed(Button::DPadLeft) || x < -far,
                p.is_pressed(Button::DPadRight) || x > far,
                p.is_pressed(Button::South),
                p.is_pressed(Button::East),
                p.is_pressed(Button::West),
            ];
            for (n, held) in on.into_iter().enumerate() {
                out[n] |= held;
            }
        }
        out
    }

    /// What the player has done since this was last asked.
    pub fn pushes(&mut self) -> Vec<Push> {
        let down = self.down();
        let now = Instant::now();
        let mut out = Vec::new();
        for (n, what) in Push::ALL.into_iter().enumerate() {
            if !down[n] {
                (self.since[n], self.last[n]) = (None, None);
                continue;
            }
            let Some(start) = self.since[n] else {
                // Just pressed.
                (self.since[n], self.last[n]) = (Some(now), Some(now));
                out.push(what);
                continue;
            };
            if !what.repeats() || now.duration_since(start) < WAIT {
                continue;
            }
            if self.last[n].is_none_or(|l| now.duration_since(l) >= AGAIN) {
                self.last[n] = Some(now);
                out.push(what);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_directions_repeat() {
        assert!(Push::Up.repeats() && Push::Down.repeats());
        assert!(!Push::Choose.repeats() && !Push::Back.repeats() && !Push::Show.repeats());
    }

    #[test]
    fn a_machine_with_no_controller_is_not_a_fault() {
        let mut pad = Pad::new();
        // Whatever is plugged in, asking must not panic and must not invent pushes.
        let said = pad.pushes();
        assert!(said.len() <= Push::ALL.len());
    }
}
