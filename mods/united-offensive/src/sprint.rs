//! United Offensive's sprint. With Shift held on the keyboard, or the left stick pressed in while going forward on a
//! controller, a soldier who stands runs 1.6 times as fast for as long as the breath lasts: three seconds of it, which
//! come back in seven after a second of rest. A new sprint needs three quarters of the breath; one under way goes on
//! until it is all spent, and then the soldier is heard to breathe hard. Firing or aiming ends it.
//!
//! The host counts everybody's breath from their controls, and each computer counts that of its own player from the
//! same controls, so that it sees itself run as the host has it. The host tells each player now and then what it has
//! counted, so that the two never drift apart for long.
//!
//! While sprinting the weapon goes down as UO's weapon files say, the body runs with UO's sprint, and the stance shows
//! the running man; how much breath is left shows in the figure of the stance.

use fod_plugin::abi::{Animation, HudPart, Key, Move, ViewWeapon};
use fod_plugin::{Button, Color, Entity, Game, NOBODY, Part, Side, Stance, StateField, Vec3, Weapon, events};
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, PoisonError};

/// The game's numbers for Shift and for the left stick pressed in (docs/MODS.md).
const SHIFT: i32 = 160;
const LEFT_STICK: i32 = 221;
/// How much faster a sprint is.
const FASTER: f32 = 1.6;
/// How much of the breath a second of sprinting spends, and how much a second of rest gives back.
const SPENT: f32 = 1.0 / 3.0;
const REGAINED: f32 = 1.0 / 7.0;
/// Milliseconds of rest after a sprint before the breath comes back.
const REST: i32 = 1000;
/// The breath a new sprint needs.
const TO_START: f32 = 0.75;
/// The longest step that is counted, in milliseconds: a longer one follows a pause, not running.
const LONGEST: i32 = 250;
/// Steps kept: those the game may go through again to foresee where its own player goes.
const KEPT: usize = 256;
/// How long the host waits at most before it tells a player of their breath again, and at least, in milliseconds.
const TELL_EVERY: i32 = 1000;
const TELL_AT_MOST: i32 = 200;
/// How long a press of the stick is given to start a sprint, in milliseconds.
const STICK_GRACE: f64 = 150.0;
/// The speed at which the weapon is all the way down, in units a second: a sprint at the game's speed of 190.
const FULL_SPEED: f32 = 190.0 * FASTER;
/// How fast the weapon goes down and comes back up: all the way in a quarter of a second.
const PUT_AWAY: f32 = 4.0;
/// The stance in the panel of the HUD: `CG_PLAYER_STANCE` in the console's `ui_mp/menudef.h`.
const STANCE: u32 = Part::Piece as u32 + 20;
/// What the soldier is heard to do when the breath is spent.
const BREATH: &str = "fatigue_breath";
/// The animations of running forward with a weapon in both hands, which a sprint replaces with its own.
const RUNS: [&str; 5] = [
    "pb_combatrun_forward_loop",
    "pb_combatrun_forward_loop_heavy",
    "pb_combatrun_forward_loop_rifles",
    "pb_combatrun_forward_loop_light",
    "C_mp_mg34_run",
];
const SPRINT: &str = "pb_sprint";
/// UO's pictures: the stance while sprinting, and the figure of each stance that shows the breath.
const PICTURES: [&str; 5] =
    ["hudStanceSprint", "hudFatigueSprint", "hudFatigueStand", "hudFatigueCrouch", "hudFatigueProne"];
/// How the spent part of the figure is shown.
const SPENT_COLOR: Color = Color { r: 0.15, g: 0.15, b: 0.15, a: 0.8 };

/// A player's breath after a step.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Breath {
    /// From 0, all spent, to 1.
    left: f32,
    sprinting: bool,
    /// When the last sprint ended, on the match's clock.
    ended: i32,
}

impl Default for Breath {
    fn default() -> Self {
        Self { left: 1.0, sprinting: false, ended: i32::MIN / 2 }
    }
}

/// The breath after a step of `ms` milliseconds that ends at `now`.
fn step(was: Breath, wants: bool, ms: i32, now: i32) -> Breath {
    let seconds = ms.clamp(0, LONGEST) as f32 / 1000.0;
    let mut breath = was;
    breath.sprinting = wants && was.left > 0.0 && (was.sprinting || was.left >= TO_START);
    if breath.sprinting {
        breath.left = (was.left - SPENT * seconds).max(0.0);
        breath.sprinting = breath.left > 0.0;
    } else if now.wrapping_sub(was.ended) >= REST {
        breath.left = (was.left + REGAINED * seconds).min(1.0);
    }
    if was.sprinting && !breath.sprinting {
        breath.ended = now;
    }
    breath
}

/// A player's breath, step by step, by the time of each step's controls.
#[derive(Default)]
struct Track {
    steps: VecDeque<(i32, Breath)>,
}

impl Track {
    /// The breath before and after the step whose controls are of `time`. The game may go through a step again, and
    /// those after it: it then comes out as before.
    fn step(&mut self, time: i32, wants: bool) -> (Breath, Breath) {
        while self.steps.back().is_some_and(|s| s.0 >= time) {
            self.steps.pop_back();
        }
        let (then, was) = self.steps.back().copied().unwrap_or((time, Breath::default()));
        let now = step(was, wants, time.wrapping_sub(then), time);
        self.steps.push_back((time, now));
        if self.steps.len() > KEPT {
            self.steps.pop_front();
        }
        (was, now)
    }

    /// What the host has counted for the step of `time`.
    fn set(&mut self, time: i32, breath: Breath) {
        self.steps.retain(|s| s.0 > time);
        self.steps.push_front((time, breath));
    }

    fn now(&self) -> Breath {
        self.steps.back().map(|s| s.1).unwrap_or_default()
    }
}

/// What the host tells a player.
fn said(time: i32, breath: Breath) -> Vec<u8> {
    let mut out = Vec::with_capacity(13);
    out.extend(time.to_be_bytes());
    out.extend(breath.left.to_be_bytes());
    out.push(breath.sprinting.into());
    out.extend(breath.ended.to_be_bytes());
    out
}

fn heard(data: &[u8]) -> Option<(i32, Breath)> {
    let word = |at: usize| data.get(at..at + 4).map(|b| <[u8; 4]>::try_from(b).unwrap_or_default());
    let (time, left, ended) =
        (i32::from_be_bytes(word(0)?), f32::from_be_bytes(word(4)?), i32::from_be_bytes(word(9)?));
    let sprinting = *data.get(8)? != 0;
    (data.len() == 13 && left.is_finite()).then_some((time, Breath { left: left.clamp(0.0, 1.0), sprinting, ended }))
}

/// The keys of the player at this computer.
#[derive(Default)]
struct Keys {
    /// Shift is held, and the game was not given it.
    board: bool,
    /// When the stick was pressed in for a sprint that still goes on.
    stick: Option<f64>,
    /// The game was not given the last press of the stick, nor is it to have it let go.
    stick_taken: bool,
}

impl Keys {
    fn held(&self) -> bool {
        self.board || self.stick.is_some()
    }

    /// Whether the game is not to have the key, and what the sprint's button becomes if it changes.
    fn press(&mut self, key: i32, down: bool, menu: bool, forward: bool, clock: f64) -> (bool, Option<bool>) {
        let was = self.held();
        let taken = match (key, down) {
            (SHIFT, true) => {
                self.board = !menu;
                self.board
            }
            (SHIFT, false) => std::mem::take(&mut self.board),
            (LEFT_STICK, true) => {
                // A second press ends the sprint; without going forward the stick does what the game has it do.
                self.stick_taken = !menu && (self.stick.is_some() || forward);
                self.stick = if self.stick.is_some() || !self.stick_taken { None } else { Some(clock) };
                self.stick_taken
            }
            (LEFT_STICK, false) => std::mem::take(&mut self.stick_taken),
            _ => false,
        };
        let now = self.held();
        (taken, (now != was).then_some(now))
    }

    /// A sprint of the stick ends when the player stops going forward, or it has ended in the game. What the sprint's
    /// button becomes if it changes.
    fn going(&mut self, forward: bool, sprinting: bool, clock: f64) -> Option<bool> {
        let was = self.held();
        if self.stick.is_some_and(|since| !forward || (!sprinting && clock - since > STICK_GRACE)) {
            self.stick = None;
        }
        let now = self.held();
        (now != was).then_some(now)
    }
}

/// How a weapon is carried in a sprint, from its file.
#[derive(Clone, Copy, Default)]
struct Pose {
    /// Forward, right and up.
    moved: Vec3,
    /// Down, left and over, in degrees.
    turned: Vec3,
    /// The speed from which it begins to go down.
    from: f32,
}

/// The way forward, right and up for angles of down, left and over, in degrees.
fn axes(angles: Vec3) -> [Vec3; 3] {
    let (sp, cp) = angles.x.to_radians().sin_cos();
    let (sy, cy) = angles.y.to_radians().sin_cos();
    let (sr, cr) = angles.z.to_radians().sin_cos();
    [
        Vec3::new(cp * cy, cp * sy, -sp),
        Vec3::new(-sr * sp * cy + cr * sy, -sr * sp * sy - cr * cy, -sr * cp),
        Vec3::new(cr * sp * cy + sr * sy, cr * sp * sy - sr * cy, cr * cp),
    ]
}

#[derive(Clone)]
struct Animations {
    runs: Vec<i32>,
    sprint: i32,
}

#[derive(Default)]
struct Sprint {
    /// By side and player.
    tracks: HashMap<(u32, Entity), Track>,
    /// On the host: when each player was last told of their breath.
    told: HashMap<Entity, i32>,
    keys: Keys,
    /// Whether the player at this computer goes forward.
    forward: bool,
    animations: Option<Animations>,
    poses: HashMap<Weapon, Pose>,
    /// How far the weapon is down, from 0 to 1, and the clock then.
    down: (f32, f64),
    pictures: Option<[i32; 5]>,
}

static SPRINT_STATE: Mutex<Option<Sprint>> = Mutex::new(None);

/// Nothing of the game is called inside: it could come back here.
fn with<R>(work: impl FnOnce(&mut Sprint) -> R) -> R {
    work(SPRINT_STATE.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_default())
}

fn sprinting(side: u32, player: Entity) -> bool {
    with(|s| s.tracks.get(&(side, player)).is_some_and(|t| t.now().sprinting))
}

pub fn add(game: Game) -> Result<(), String> {
    game.before(events::KEY, move |e| key(game, e));
    game.before(events::MOVE, move |e| moved(game, e));
    game.after(events::MOVE, move |e| local(game, e));
    game.before(events::MOVE_SPEED, |e| {
        if e.on_ground != 0 && sprinting(e.side, e.player) {
            e.scale *= FASTER;
        }
    });
    game.before(events::ANIMATION, move |e| animation(game, e));
    game.before(events::VIEW_WEAPON, move |e| weapon(game, e));
    game.before(events::HUD_PART, move |e| sprint_stance(game, e));
    game.after(events::HUD_PART, move |e| rest_stance(game, e));
    game.after(events::PLAYER_SPAWN, |e| {
        with(|s| {
            s.tracks.remove(&(Side::Server as u32, e.player));
            s.told.remove(&e.player);
        });
    });
    game.after(events::PLAYER_DISCONNECT, |e| {
        with(|s| {
            s.tracks.remove(&(Side::Server as u32, e.player));
            s.told.remove(&e.player);
        });
    });
    game.after(events::MAP_START, |_| {
        with(|s| {
            s.tracks.clear();
            s.told.clear();
        });
    });
    let heard_from_host = game.on_message(move |from, data| {
        let (Some((time, breath)), Some(me)) = (heard(data).filter(|_| from == NOBODY), game.local_player()) else {
            return;
        };
        with(|s| s.tracks.entry((Side::Client as u32, me)).or_default().set(time, breath));
    });
    heard_from_host.then_some(()).ok_or_else(|| "the sprint cannot hear from the host".into())
}

fn key(game: Game, e: &mut Key) {
    if e.key != SHIFT && e.key != LEFT_STICK {
        return;
    }
    let (menu, clock) = (game.in_menu(), game.clock());
    let (taken, held) = with(|s| s.keys.press(e.key, e.down != 0, menu, s.forward, clock));
    if taken {
        e.head.cancel = 1;
    }
    if let Some(held) = held {
        game.hold(Button::Mod1, held);
    }
}

/// A step of a player's moving, on either side.
fn moved(game: Game, e: &mut Move) {
    let Some(state) = game.state_at(e.state) else { return };
    let c = e.controls;
    let alive = state.int(StateField::MoveType) == 0 && state.int(StateField::Health) > 0;
    let stands = state.int(StateField::Stance) == Stance::Stand as i32;
    let busy = c.buttons & (Button::Attack as u32 | Button::Aim as u32) != 0;
    let wants = c.buttons & Button::Mod1 as u32 != 0 && c.forward > 0 && alive && stands && !busy;
    let host = e.side == Side::Server as u32;
    let (was, now, tell) = with(|s| {
        let (was, now) = s.tracks.entry((e.side, e.player)).or_default().step(c.time, wants);
        let tell = host && {
            let gap = s.told.get(&e.player).map(|&t| c.time.wrapping_sub(t));
            let due = gap.is_none_or(|g| !(0..TELL_EVERY).contains(&g))
                || (was.sprinting != now.sprinting && gap.is_some_and(|g| g >= TELL_AT_MOST));
            if due {
                s.told.insert(e.player, c.time);
            }
            due
        };
        (was, now, tell)
    });
    if host && was.sprinting && now.left == 0.0 {
        game.sound(BREATH, e.player);
    }
    if tell {
        game.send_to_player(e.player, &said(c.time, now));
    }
}

/// After a step of the player at this computer, as it foresees it.
fn local(game: Game, e: &mut Move) {
    if e.side != Side::Client as u32 || game.local_player() != Some(e.player) {
        return;
    }
    let (forward, clock) = (e.controls.forward > 0, game.clock());
    let held = with(|s| {
        s.forward = forward;
        let sprinting = s.tracks.get(&(e.side, e.player)).is_some_and(|t| t.now().sprinting);
        s.keys.going(forward, sprinting, clock)
    });
    if let Some(held) = held {
        game.hold(Button::Mod1, held);
    }
}

fn animation(game: Game, e: &mut Animation) {
    if !sprinting(e.side, e.player) {
        return;
    }
    let known = with(|s| s.animations.clone());
    let Some(animations) = known.or_else(|| {
        let found = Animations {
            runs: RUNS.iter().filter_map(|n| game.animation(n)).collect(),
            sprint: game.animation(SPRINT)?,
        };
        with(|s| s.animations = Some(found.clone()));
        Some(found)
    }) else {
        return;
    };
    if animations.runs.contains(&e.animation) {
        e.animation = animations.sprint;
    }
}

/// Puts the weapon in the hands of the player at this computer down for a sprint.
fn weapon(game: Game, e: &mut ViewWeapon) {
    let side = Side::Client as u32;
    let known = with(|s| s.poses.get(&e.weapon).copied());
    let pose = known.unwrap_or_else(|| {
        let number = |word: &str| game.weapon_file(e.weapon, word).trim().parse::<f32>().unwrap_or(0.0);
        let found = Pose {
            moved: Vec3::new(number("sprintMoveF"), number("sprintMoveR"), number("sprintMoveU")),
            turned: Vec3::new(number("sprintRotP"), number("sprintRotY"), number("sprintRotR")),
            from: number("sprintMoveMinSpeed"),
        };
        with(|s| s.poses.insert(e.weapon, found));
        found
    });
    let speed = game.local_state().map_or(0.0, |s| {
        let v = s.vec3(StateField::Velocity);
        v.x.hypot(v.y)
    });
    let clock = game.clock();
    let down = with(|s| {
        let sprinting = s.tracks.get(&(side, e.player)).is_some_and(|t| t.now().sprinting);
        let wanted =
            if sprinting { ((speed - pose.from) / (FULL_SPEED - pose.from).max(1.0)).clamp(0.0, 1.0) } else { 0.0 };
        let (at, then) = s.down;
        let most = PUT_AWAY * ((clock - then) / 1000.0).clamp(0.0, 0.1) as f32;
        s.down = (at + (wanted - at).clamp(-most, most), clock);
        s.down.0
    });
    if down > 0.0 {
        let [forward, right, up] = axes(e.angles);
        let m = pose.moved * down;
        e.origin = e.origin + forward * m.x + right * m.y + up * m.z;
        e.angles = e.angles + pose.turned * down;
    }
}

/// The breath of the player at this computer, and UO's pictures for it.
fn shown(game: Game) -> Option<(Breath, [i32; 5])> {
    let me = game.local_player()?;
    let known = with(|s| s.pictures);
    let pictures = known.unwrap_or_else(|| {
        let found = PICTURES.map(|p| game.picture(p));
        with(|s| s.pictures = Some(found));
        found
    });
    let breath = with(|s| s.tracks.get(&(Side::Client as u32, me)).map(Track::now))?;
    Some((breath, pictures))
}

/// While sprinting, the stance is UO's running man, filled up to the breath that is left.
fn sprint_stance(game: Game, e: &mut HudPart) {
    if e.part != STANCE {
        return;
    }
    let Some((breath, [stance, figure, ..])) = shown(game).filter(|s| s.0.sprinting) else { return };
    if stance == 0 || figure == 0 {
        return;
    }
    e.head.cancel = 1;
    game.draw(stance, e.x, e.y, e.width, e.height, Color::WHITE);
    let spent = 1.0 - breath.left;
    let place = [e.x, e.y + e.height * spent, e.width, e.height * breath.left];
    game.draw_part(figure, place, [0.0, spent, 1.0, 1.0], Color::WHITE);
}

/// While the breath comes back, what is spent of it is dark in the figure of the stance.
fn rest_stance(game: Game, e: &mut HudPart) {
    if e.part != STANCE {
        return;
    }
    let Some((breath, pictures)) = shown(game).filter(|s| !s.0.sprinting && s.0.left < 1.0) else { return };
    let stance = game.local_state().map_or(0, |s| s.int(StateField::Stance));
    let figure = pictures[2 + stance.clamp(0, 2) as usize];
    if figure == 0 {
        return;
    }
    let spent = 1.0 - breath.left;
    game.draw_part(figure, [e.x, e.y, e.width, e.height * spent], [0.0, 0.0, 1.0, spent], SPENT_COLOR);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Steps of 50 milliseconds from `from`, each wanting a sprint or not, and the breath after each.
    fn run(track: &mut Track, from: i32, wants: &[bool]) -> Vec<Breath> {
        wants.iter().zip(1..).map(|(&w, n)| track.step(from + n * 50, w).1).collect()
    }

    #[test]
    fn a_sprint_lasts_three_seconds() {
        let mut track = Track::default();
        let all = run(&mut track, 0, &[true; 70]);
        // The first step only begins it: the breath before it counts from nothing. Then 60 steps of 50 milliseconds.
        let end = all.iter().position(|b| !b.sprinting).unwrap();
        assert!((59..=61).contains(&end), "{end}");
        assert_eq!((all[end].left, all[end].ended), (0.0, (end as i32 + 1) * 50));
        // Held on, it does not begin again.
        assert!(all[end..].iter().all(|b| !b.sprinting));
    }

    #[test]
    fn the_breath_comes_back_after_a_rest() {
        let spent = Breath { left: 0.0, sprinting: false, ended: 0 };
        // Nothing comes back in the first second.
        assert_eq!(step(spent, false, 50, 1000 - 1).left, 0.0);
        let mut b = spent;
        for n in 0..(7000 / 50) {
            b = step(b, false, 50, 1000 + n * 50);
        }
        assert!((b.left - 1.0).abs() < 1e-3, "{b:?}");
    }

    #[test]
    fn a_new_sprint_needs_three_quarters() {
        let low = Breath { left: 0.7, sprinting: false, ended: -10_000 };
        assert!(!step(low, true, 50, 0).sprinting);
        let enough = Breath { left: 0.75, ..low };
        assert!(step(enough, true, 50, 0).sprinting);
        // One under way goes on below it.
        let going = Breath { left: 0.2, sprinting: true, ..low };
        assert!(step(going, true, 50, 0).sprinting);
        assert!(!step(going, false, 50, 0).sprinting);
    }

    #[test]
    fn a_step_gone_through_again_comes_out_the_same() {
        let mut track = Track::default();
        run(&mut track, 0, &[true; 10]);
        let first = track.now();
        // The game foresees from the fourth step on again.
        run(&mut track, 150, &[true; 7]);
        assert_eq!(track.now(), first);
        assert_eq!(track.steps.len(), 10);
    }

    #[test]
    fn what_the_host_says_holds_from_its_step_on() {
        let mut track = Track::default();
        run(&mut track, 0, &[true; 10]);
        let host = Breath { left: 0.5, sprinting: true, ended: 7 };
        track.set(250, host);
        assert_eq!(track.steps.front(), Some(&(250, host)));
        let next = track.step(300, true).1;
        assert!((next.left - (0.5 - SPENT * 0.05)).abs() < 1e-6, "{next:?}");
    }

    #[test]
    fn the_host_s_words_come_through() {
        let b = Breath { left: 0.25, sprinting: true, ended: -3 };
        assert_eq!(heard(&said(123_456, b)), Some((123_456, b)));
        assert_eq!(heard(&said(1, b)[..12]), None);
    }

    #[test]
    fn shift_is_the_sprint_outside_menus() {
        let mut keys = Keys::default();
        assert_eq!(keys.press(SHIFT, true, false, false, 0.0), (true, Some(true)));
        assert_eq!(keys.press(SHIFT, false, false, false, 0.0), (true, Some(false)));
        // In a menu the game has it, down and up.
        assert_eq!(keys.press(SHIFT, true, true, false, 0.0), (false, None));
        assert_eq!(keys.press(SHIFT, false, true, false, 0.0), (false, None));
        assert_eq!(keys.press(b'v'.into(), true, false, false, 0.0), (false, None));
    }

    #[test]
    fn the_stick_sprints_only_going_forward() {
        let mut keys = Keys::default();
        // Standing still, it does what the game has it do.
        assert_eq!(keys.press(LEFT_STICK, true, false, false, 0.0), (false, None));
        assert_eq!(keys.press(LEFT_STICK, false, false, false, 0.0), (false, None));
        // Going forward, it starts a sprint that goes on when it is let go.
        assert_eq!(keys.press(LEFT_STICK, true, false, true, 0.0), (true, Some(true)));
        assert_eq!(keys.press(LEFT_STICK, false, false, true, 10.0), (true, None));
        assert_eq!(keys.going(true, true, 500.0), None);
        // It ends when the player stops.
        assert_eq!(keys.going(false, true, 600.0), Some(false));
        // Or when the game has ended it, but not before it could begin.
        keys.press(LEFT_STICK, true, false, true, 1000.0);
        assert_eq!(keys.going(true, false, 1100.0), None);
        assert_eq!(keys.going(true, false, 1200.0), Some(false));
        // A second press ends it too.
        keys.press(LEFT_STICK, true, false, true, 2000.0);
        assert_eq!(keys.press(LEFT_STICK, true, false, true, 2100.0), (true, Some(false)));
    }

    #[test]
    fn axes_of_no_angles_are_the_world_s() {
        let [f, r, u] = axes(Vec3::default());
        assert_eq!((f, r, u), (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)));
        // Looking left, forward is the world's y.
        let [f, ..] = axes(Vec3::new(0.0, 90.0, 0.0));
        assert!((f.y - 1.0).abs() < 1e-6 && f.x.abs() < 1e-6);
    }
}
