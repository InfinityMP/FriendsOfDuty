//! START and SELECT together, which open our options and must not reach the game.

use std::time::{Duration, Instant};

/// How long one of the two waits for the other.
const WAIT: Duration = Duration::from_millis(70);
/// How long the game sees a button that was let go before its time was up.
const TAP: Duration = Duration::from_millis(50);

#[derive(Default)]
pub struct Chord {
    /// When each went down, if it is down.
    since: [Option<Instant>; 2],
    /// Until when the game sees each, though it is up.
    tap: [Option<Instant>; 2],
    /// Both were down: nothing counts until both are up.
    used: bool,
}

impl Chord {
    /// Takes which of the two are down, and gives which the game may see, and whether both have just come together.
    pub fn next(&mut self, down: [bool; 2], now: Instant) -> ([bool; 2], bool) {
        let was_used = self.used;
        self.used = if self.used { down[0] || down[1] } else { down[0] && down[1] };
        if self.used {
            (self.since, self.tap) = ([None; 2], [None; 2]);
            return ([false; 2], !was_used);
        }
        let mut seen = [false; 2];
        for n in 0..2 {
            if down[n] {
                let since = *self.since[n].get_or_insert(now);
                seen[n] = now.duration_since(since) >= WAIT;
            } else if let Some(since) = self.since[n].take()
                && now.duration_since(since) < WAIT
            {
                self.tap[n] = Some(now + TAP);
            }
            seen[n] |= self.tap[n].is_some_and(|t| now < t);
        }
        (seen, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn together_and_alone() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut c = Chord::default();
        assert_eq!(c.next([true, false], at(0)), ([false; 2], false));
        assert_eq!(c.next([true, true], at(30)), ([false; 2], true));
        assert_eq!(c.next([true, true], at(200)), ([false; 2], false));
        assert_eq!(c.next([true, false], at(300)), ([false; 2], false), "let go one after the other");
        assert_eq!(c.next([false, false], at(310)), ([false; 2], false));
        // Held alone.
        assert_eq!(c.next([true, false], at(400)).0, [false; 2]);
        assert_eq!(c.next([true, false], at(480)).0, [true, false]);
        assert_eq!(c.next([false, false], at(490)).0, [false; 2]);
        // Tapped: the game sees it a little later.
        c.next([false, true], at(600));
        assert_eq!(c.next([false, false], at(620)).0, [false, true]);
        assert_eq!(c.next([false, false], at(700)).0, [false; 2]);
    }
}
