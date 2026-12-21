//! The console's message boxes: a text over everything else, and what the player may answer.

use crate::buttons::Button;
use crate::letters::{self, Weight};
use crate::pages::{Layout, Painter, plate};
use crate::shape::{COAL, FOG, IRON, SIGNAL, thin};
use crate::{Answer, Input, Overlay, Shape, Spot};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ask {
    /// It goes by itself.
    Nothing,
    /// To say that they read it.
    Fine,
    YesOrNo,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Message {
    text: String,
    ask: Ask,
    since: Instant,
}

/// What goes by itself may go at once, and is not worth a flash. What asks something may come while the player
/// presses keys for the game, which are no answer.
const SETTLED: Duration = Duration::from_millis(500);

const WIDE: f32 = 760.0;
const SIDE: f32 = 48.0;
/// The most room for the text, and the sizes to try for it.
const HIGH: f32 = 420.0;
const SIZES: [f32; 3] = [17.0, 14.0, 11.0];
const LINE: f32 = 1.75;

/// The text in lines, and how large they are written.
fn lines(text: &str) -> (Vec<String>, f32) {
    let wrapped =
        |size| -> Vec<String> { text.trim().lines().flat_map(|l| letters::wrap(l, size, WIDE - 2.0 * SIDE)).collect() };
    let fits = |size: f32| (HIGH / (size * LINE)) as usize;
    let last = SIZES[SIZES.len() - 1];
    let size = SIZES.into_iter().find(|s| wrapped(*s).len() <= fits(*s)).unwrap_or(last);
    let mut lines = wrapped(size);
    lines.truncate(fits(size));
    (lines, size)
}

impl Overlay {
    /// The message to show from now on, or none.
    pub fn tell(&mut self, message: Option<(String, Ask)>, now: Instant) {
        let same = match (&self.message, &message) {
            (Some(m), Some((text, ask))) => m.text == *text && m.ask == *ask,
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.message = message.map(|(text, ask)| Message { text, ask, since: now });
            self.slides = None;
        }
    }

    pub(crate) fn asks(&self) -> bool {
        self.message.as_ref().is_some_and(|m| m.ask != Ask::Nothing)
    }

    /// What `i` answers. The message is gone with it.
    pub(crate) fn reply(&mut self, i: Input) -> Answer {
        let Some(m) = self.message.as_ref().filter(|m| m.since.elapsed() >= SETTLED) else { return Answer::Nothing };
        let yes = match i {
            Input::Accept => true,
            Input::Back => m.ask == Ask::Fine,
            Input::Press => match self.under() {
                Some(Spot::Yes) => true,
                Some(Spot::No) => false,
                _ => return Answer::Nothing,
            },
            _ => return Answer::Nothing,
        };
        self.message = None;
        if yes { Answer::Yes } else { Answer::No }
    }

    pub(crate) fn lay_message(&self) -> Option<Layout> {
        let m = self.message.as_ref()?;
        if m.ask == Ask::Nothing && m.since.elapsed() < SETTLED {
            return None;
        }
        let (lines, size) = lines(&m.text);
        let text = lines.len() as f32 * size * LINE;
        let foot = if m.ask == Ask::Nothing { 0.0 } else { 78.0 };
        let high = 88.0 + text + foot;
        let r = [(1280.0 - WIDE) / 2.0, (720.0 - high) / 2.0, WIDE, high];
        let mut p = Painter::new(self.size, self.pointer);
        p.shade(if m.ask == Ask::Nothing { 0.3 } else { 0.62 });
        plate(&mut p, r);
        for (n, line) in lines.iter().enumerate() {
            let middle = r[1] + 44.0 + (n as f32 + 0.5) * size * LINE;
            p.middle(line, [640.0, middle], size, Weight::Plain, FOG);
        }
        let answers: &[_] = match m.ask {
            Ask::Nothing => &[],
            Ask::Fine => &[(Spot::Yes, Button::Cross, "OK")],
            Ask::YesOrNo => &[(Spot::Yes, Button::Cross, "YES"), (Spot::No, Button::Circle, "NO")],
        };
        let (wide, gap) = (190.0, 20.0);
        let first = 640.0 - (answers.len() as f32 * (wide + gap) - gap) / 2.0;
        for (n, (spot, button, name)) in answers.iter().enumerate() {
            let at = [first + n as f32 * (wide + gap), r[1] + high - 88.0, wide, 50.0];
            let hot = p.spot(*spot, at);
            p.add(Shape::cut(at, 9.0, if hot { SIGNAL } else { IRON }));
            if !hot {
                p.add(Shape::cut(at, 9.0, thin(SIGNAL, 0.7)).frame(2.0));
            }
            let half = (34.0 + 12.0 + letters::width(name, 16.0)) / 2.0;
            let (left, middle) = (at[0] + wide / 2.0 - half, at[1] + 25.0);
            p.button(*button, self.look(), [left, middle - 17.0], 34.0);
            p.text(name, [left + 46.0, middle - 8.0], 16.0, Weight::Bold, if hot { COAL } else { FOG });
        }
        Some(p.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Settings;

    fn long_ago() -> Instant {
        Instant::now() - Duration::from_secs(2)
    }

    fn told(text: &str, ask: Ask) -> Overlay {
        let mut o = Overlay::new(Settings::default());
        o.tell(Some((text.into(), ask)), long_ago());
        o.draw(1280.0, 720.0);
        o
    }

    #[test]
    fn answers() {
        for (ask, input, answer) in [
            (Ask::Fine, Input::Accept, Answer::Yes),
            (Ask::Fine, Input::Back, Answer::Yes),
            (Ask::YesOrNo, Input::Accept, Answer::Yes),
            (Ask::YesOrNo, Input::Back, Answer::No),
        ] {
            let mut o = told("Connection lost", ask);
            assert!(o.takes());
            assert_eq!(o.give(Input::Toggle), Answer::Nothing);
            assert_eq!(o.give(input), answer);
            assert!(!o.takes() && !o.open && o.draw(1280.0, 720.0).is_empty());
        }
    }

    #[test]
    fn the_mouse_answers() {
        for (spot, answer) in [(Spot::Yes, Answer::Yes), (Spot::No, Answer::No)] {
            let mut o = told("Leave the game?", Ask::YesOrNo);
            assert_eq!(o.give(Input::Press), Answer::Nothing, "it points at nothing yet");
            let r = o.lay_message().expect("shown").spots.into_iter().find(|s| s.0 == spot).expect("there").1;
            o.give(Input::Point(r[0] + 5.0, r[1] + 5.0));
            assert_eq!(o.give(Input::Press), answer);
        }
    }

    #[test]
    fn a_message_comes_before_the_options() {
        let mut o = told("Connection lost", Ask::Fine);
        o.open = true;
        let before = o.settings.clone();
        assert_eq!(o.give(Input::Right), Answer::Nothing);
        assert_eq!(o.give(Input::Accept), Answer::Yes);
        assert!(o.open && o.settings == before);
    }

    #[test]
    fn what_goes_by_itself_waits_and_takes_nothing() {
        let mut o = told("Please reconnect controller", Ask::Nothing);
        assert!(!o.takes() && !o.draw(1280.0, 720.0).is_empty());
        assert_eq!(o.give(Input::Accept), Answer::Nothing);
        o.tell(None, Instant::now());
        o.tell(Some(("Please reconnect controller".into(), Ask::Nothing)), Instant::now());
        assert!(o.draw(1280.0, 720.0).is_empty());
    }

    #[test]
    fn keys_for_the_game_are_no_answer() {
        let mut o = Overlay::new(Settings::default());
        o.tell(Some(("Connection lost".into(), Ask::Fine)), Instant::now());
        assert!(!o.draw(1280.0, 720.0).is_empty());
        assert_eq!(o.give(Input::Accept), Answer::Nothing);
        assert!(o.takes());
    }

    #[test]
    fn long_texts_stay_on_the_screen() {
        for text in ["W ".repeat(250), "A\n".repeat(250), "word\r\n\r\nword".into(), "W".repeat(500), String::new()] {
            for ask in [Ask::Nothing, Ask::Fine, Ask::YesOrNo] {
                // The first shape is the shade.
                for s in &told(&text, ask).lay_message().expect("shown").shapes[1..] {
                    for p in [s.from, s.to] {
                        assert!(p[0] >= 0.0 && p[0] <= 1280.0 && p[1] >= 0.0 && p[1] <= 720.0, "{s:?}");
                    }
                }
            }
        }
        assert_eq!(lines("one\n\ntwo").0, ["one", "", "two"]);
    }
}
