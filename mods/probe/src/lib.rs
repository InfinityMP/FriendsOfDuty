//! For developers: a mod that uses everything the plugin ABI has in a real match, and tells in the log what works.
//!
//! It plays deathmatch by itself, against a player the game makes for tests: it changes the script of that kind of match
//! so that both join, and then goes through its steps. Start the game with `--mod mods/probe --map mp_carentan`.

use fod_plugin::{
    Align, Ammo, Button, Color, Corner, Entity, EntityField, Game, Hurt, MessagePlace, NOBODY, Phase, StateField,
    Value, Vec3, WORLD, events, text,
};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

const SCRIPT: &str = "maps/mp/gametypes/dm.gsc";
/// What is added to it.
const JOIN: &str = r#"
fod_probe()
{
	while(1)
	{
		wait 0.5;
		players = getentarray("player", "classname");
		if(players.size > 0)
			break;
	}
	me = players[0];
	wait 1;
	me notify("menuresponse", game["menu_team"], "allies");
	wait 0.5;
	me notify("menuresponse", game["menu_weapon_allies"], "m1garand_mp");
	bot = addtestclient();
	wait 1;
	bot notify("menuresponse", game["menu_team"], "axis");
	wait 0.5;
	bot notify("menuresponse", game["menu_weapon_axis"], "kar98k_mp");
	wait 1;
	back = probe_values(7, 2.5, "words", (1, 2, 3), me);
	probe_says("vector", back == (4, 5, 6));
	probe_says("nothing", !isdefined(probe_nothing()));
	probe_says("text", me probe_method("a") == "a of a player");
	probe_says("entity", probe_entity() == me);
	me thread probe_wait();
	probe_says("a thread", 1);
	wait 0.2;
	probe_says("a wait", 1);
	probe_ready(me, bot);
}

probe_wait()
{
	self waittill("fod_probe_wakes");
	probe_says("waiting", 1);
}
"#;

/// What is known so far. It is used on the game's main thread only.
#[derive(Default)]
struct Probe {
    good: Cell<u32>,
    bad: Cell<u32>,
    /// How often each event was told, before and after.
    told: RefCell<BTreeMap<String, [u32; 2]>>,
    /// The two players, when they are in the match.
    pair: Cell<Option<(Entity, Entity)>>,
    step: Cell<usize>,
    /// When the next step is due, by the match's clock.
    due: Cell<i32>,
    /// What the damage callback is to do with the next hit: nothing, cancel it, or make it this much.
    hit: Cell<Option<i32>>,
    last: RefCell<Last>,
    /// The player goes ahead by itself, and how fast.
    walks: Cell<bool>,
    /// Which way: ahead and to the right, from -127 to 127.
    way: Cell<(i32, i32)>,
    /// Where the player looks, whatever the mouse does over a window.
    look: Cell<Option<Vec3>>,
    speed: Cell<f32>,
    start: Cell<Vec3>,
    pictures: Cell<[i32; 3]>,
    model: Cell<i32>,
    drawn: Cell<bool>,
    done: Cell<bool>,
}

/// The last of some events.
#[derive(Default)]
struct Last {
    damage: Option<Told>,
    bullet: Option<(Entity, i32, u32, f32)>,
    killed: Option<(Entity, String, i32)>,
    view: Option<Vec3>,
    jump: f32,
    launched: Entity,
    messages: Vec<String>,
}

#[derive(Clone, Debug)]
struct Told {
    victim: Entity,
    attacker: Entity,
    weapon: i32,
    damage: i32,
    base: i32,
    scale: f32,
    location: String,
    means: String,
    before: i32,
    after: i32,
}

impl Probe {
    fn say(&self, game: Game, what: &str, good: bool, more: &dyn std::fmt::Debug) {
        let count = if good { &self.good } else { &self.bad };
        count.set(count.get() + 1);
        game.log(&format!("{} {what}: {more:?}", if good { "ok    " } else { "FAILED" }));
    }
}

fn load(game: Game) -> Result<(), String> {
    // It lives as long as the game.
    let p: &'static Probe = Box::leak(Box::default());
    let options = (game.number("number"), game.switch("switch"), game.choice("word"), game.number("none"));
    p.say(game, "options", options == (2.5, true, "this".into(), 0.0), &options);
    p.say(game, "folders", game.folder().join("mod.json").is_file() && game.data_folder().is_dir(), &game.folder());
    p.say(game, "other mods", game.has_mod("probe") && !game.has_mod("nobody"), &());

    let script = game.read_file(SCRIPT).ok_or("the script of deathmatch is not there")?;
    let script = String::from_utf8_lossy(&script).into_owned();
    const BOTS: &str = "//\tthread addBotClients(); // For development testing";
    if !script.contains(BOTS) {
        return Err("the script of deathmatch is not the one this was made for".into());
    }
    let script = script.replace(BOTS, "\tthread fod_probe();") + JOIN;
    p.say(game, "replacing a file", game.replace_file(SCRIPT, script.as_bytes()), &script.len());

    scripts(game, p);
    count_events(game, p);
    watch(game, p);
    game.command("probe_command", move |line| p.say(game, "a command", line == "probe_command one two", &line));
    game.on_message(move |from, data| {
        if from == NOBODY {
            p.say(game, "a message from the host", data == b"back", &data);
        } else {
            let good = data == [0, 1, 255] && game.send_to_player(from, b"back");
            p.say(game, "a message to the host", good, &(from, data));
        }
    });
    let sin = game.address("G_SoundAliasIndex");
    let hooked: &'static Cell<bool> = Box::leak(Box::default());
    let added = game.hook(sin, 0, move |call| {
        let name = game.text_at(call.int(0) as u32);
        call.next();
        if name == "weap_bar_fire" && !hooked.replace(true) {
            p.say(game, "a hook", call.result() > 0, &(name, call.result()));
        }
    });
    p.say(game, "adding a hook", sin != 0 && added, &sin);
    game.after(events::SERVER_FRAME, move |e| {
        if let Some((me, bot)) = p.pair.get()
            && e.time >= p.due.get()
            && !p.done.get()
        {
            step(game, p, me, bot);
        }
    });
    Ok(())
}
fod_plugin::plugin!(load);

fn scripts(game: Game, p: &'static Probe) {
    game.script_function("probe_values", move |s| {
        let got = (s.count(), s.int(0), s.float(1), s.text(2), s.vec3(3), s.entity_at(4));
        let good = got == (5, 7, 2.5, "words".into(), Vec3::new(1.0, 2.0, 3.0), 0);
        p.say(game, "what a script gives", good, &got);
        s.give_vec3(Vec3::new(4.0, 5.0, 6.0));
    });
    game.script_function("probe_nothing", |_| {});
    game.script_function("probe_entity", |s| s.give_entity(0));
    game.script_method("probe_method", move |s| {
        let class = game.entity_text(s.entity(), EntityField::ClassName);
        s.give_text(&format!("{} of a {class}", s.text(0)));
    });
    game.script_function("probe_says", move |s| {
        p.say(game, &format!("the script's word on {}", s.text(0)), s.int(1) != 0, &s.int(1));
    });
    game.script_function("probe_ready", move |s| {
        let pair = (s.entity_at(0), s.entity_at(1));
        p.pair.set(Some(pair));
        p.due.set(game.time() + 500);
        let frames = p.told.borrow().get("ServerFrame").copied();
        p.say(game, "both are ready", pair.1 > 0 && frames.is_some_and(|f| f[1] > 50), &(pair, frames, game.time()));
    });
}

fn count_events(game: Game, p: &'static Probe) {
    macro_rules! count {
        ($($kind:ident)*) => {$(
            for phase in [Phase::Before, Phase::After] {
                game.on(events::$kind, phase, 1000, move |e| {
                    let head = e.head;
                    let whole = head.size as usize == size_of_val(e) && head.phase == phase as u32;
                    let mut told = p.told.borrow_mut();
                    let entry = told.entry(format!("{:?}", events::$kind.number)).or_default();
                    entry[phase as usize] += u32::from(whole);
                });
            }
        )*};
    }
    count!(SERVER_FRAME MAP_START MAP_END PLAYER_CONNECT PLAYER_BEGIN PLAYER_DISCONNECT PLAYER_SPAWN PLAYER_DAMAGE
        PLAYER_KILLED ENTITY_DAMAGE PLAYER_THINK CHAT PLAYER_COMMAND MOVE MOVE_SPEED JUMP ANIMATION FIRE BULLET MELEE LAUNCH
        EXPLOSION NOTIFY FRAME VIEW VIEW_WEAPON SCENE_DRAW HUD_DRAW HUD_PART ENTITY_EVENT MESSAGE SERVER_COMMAND SOUND
        MENU_OPEN MENU_CLOSE MENU_DRAW KEY FILE_READ);
}

fn watch(game: Game, p: &'static Probe) {
    game.after(events::MAP_START, move |e| {
        // SAFETY: the game's own texts.
        let (map, kind) = unsafe { (text(e.map).into_owned(), text(e.game_type).into_owned()) };
        p.say(game, "the start of a map", map == game.map() && kind == "dm", &(map, kind));
        // The game counts its players for tests here, and takes number 0 for the one at this computer.
        const TESTS: u32 = 0x9C_430C;
        game.set_u32(TESTS, game.u32_at(TESTS).max(1));
        let ready = (
            game.prepare_effect("fx/explosions/grenade1.efx"),
            game.prepare_model("xmodel/health_medium"),
            game.prepare_weapon("fraggrenade_mp"),
        );
        p.say(game, "preparing", ready == (true, true, true), &ready);
    });
    game.before(events::PLAYER_DAMAGE, move |e| match p.hit.take() {
        Some(0) => e.head.cancel = 1,
        Some(n) => e.damage = n,
        None => {}
    });
    game.after(events::PLAYER_DAMAGE, move |e| {
        // SAFETY: the game's own texts.
        let (location, means) = unsafe { (text(e.hit_location_name).into(), text(e.means_name).into()) };
        p.last.borrow_mut().damage = Some(Told {
            victim: e.victim,
            attacker: e.attacker,
            weapon: e.weapon,
            damage: e.damage,
            base: e.base_damage,
            scale: e.location_scale,
            location,
            means,
            before: e.health_before,
            after: e.health_after,
        });
    });
    game.after(events::PLAYER_KILLED, move |e| {
        // SAFETY: the game's own text.
        let means = unsafe { text(e.means_name).into_owned() };
        p.last.borrow_mut().killed = Some((e.victim, means, e.weapon));
    });
    game.after(events::BULLET, move |e| {
        let t = e.trace;
        p.last.borrow_mut().bullet = Some((t.entity, e.damage, t.hit_location, t.fraction));
    });
    game.after(events::JUMP, move |e| p.last.borrow_mut().jump = e.speed);
    game.after(events::LAUNCH, move |e| p.last.borrow_mut().launched = e.entity);
    game.before(events::MOVE, move |e| {
        let Some((me, bot)) = p.pair.get() else { return };
        // The game's test players do things at random, and could shoot.
        if e.player == bot {
            (e.controls.buttons, e.controls.forward, e.controls.right, e.controls.up) = (0, 0, 0, 0);
        }
        if e.player != me {
            return;
        }
        e.controls.angles = *p.look.get().get_or_insert(e.controls.angles);
        p.look.set(Some(e.controls.angles));
        if p.walks.get() {
            (e.controls.forward, e.controls.right) = p.way.get();
        }
    });
    game.before(events::MOVE_SPEED, move |e| {
        if p.pair.get().is_some_and(|(me, _)| me == e.player) {
            e.scale = p.speed.get().max(1.0);
        }
    });
    game.after(events::VIEW, move |e| p.last.borrow_mut().view = Some(e.origin));
    game.before(events::MESSAGE, move |e| {
        // SAFETY: the game's own text.
        p.last.borrow_mut().messages.push(unsafe { text(e.text).into_owned() });
    });
    draw(game, p);
}

fn draw(game: Game, p: &'static Probe) {
    game.after(events::HUD_DRAW, move |_| {
        if p.pair.get().is_none() {
            return;
        }
        if p.pictures.get()[0] == 0 {
            let points: Vec<u8> = (0..32 * 32u32)
                .flat_map(|n| if (n / 32 / 8 + n % 32 / 8) % 2 == 0 { [255, 80, 0, 255] } else { [0, 80, 255, 160] })
                .collect();
            let own = game.picture_from("board", 32, 32, &points);
            p.pictures.set([game.picture("gfx/hud/hud@health_back.tga"), own, game.picture("white")]);
        }
        let [theirs, own, white] = p.pictures.get();
        game.fill(20.0, 100.0, 200.0, 60.0, Color::new(0.0, 0.0, 0.0, 0.6));
        let words = "Friends of Duty: probe";
        game.text(words, 30.0, 120.0, 14.0, Align::Left, Color::new(1.0, 0.9, 0.4, 1.0));
        game.text(&format!("step {}", p.step.get()), 210.0, 145.0, 10.0, Align::Right, Color::WHITE);
        game.draw(own, 30.0, 126.0, 24.0, 24.0, Color::WHITE);
        // SAFETY: a table of the game's, with numbers only.
        unsafe { (game.screen().draw_turned)(own, 70.0, 126.0, 24.0, 24.0, 30.0, Color::WHITE) };
        game.draw(theirs, 110.0, 130.0, 50.0, 10.0, Color::WHITE);
        if !p.drawn.replace(true) {
            let width = (game.text_width(words, 14.0), game.text_width(words, 28.0));
            let good = width.0 > 60.0 && (width.1 / width.0 - 2.0).abs() < 0.3;
            p.say(game, "the width of a text", good, &width);
            p.say(game, "pictures", theirs > 0 && own > 0 && white > 0, &p.pictures.get());
        }
    });
    game.before(events::SCENE_DRAW, move |_| {
        // Before the player's eye, where a picture of the game shows them.
        let (Some(eye), Some(state)) = (p.last.borrow().view, game.local_state()) else { return };
        if p.pair.get().is_none() {
            return;
        }
        if p.model.get() == 0 {
            p.model.set(game.model("xmodel/health_medium"));
        }
        let ahead = Vec3::ahead(Vec3::new(0.0, state.vec3(StateField::ViewAngles).y, 0.0));
        // Left of the middle, clear of the player's own weapon.
        let left = Vec3::new(-ahead.y, ahead.x, 0.0);
        let above = eye + ahead * 80.0 + left * 25.0 - Vec3::new(0.0, 0.0, 20.0);
        let angles = Vec3::new(0.0, (game.clock() / 10.0 % 360.0) as f32, 0.0);
        let corner = |x: f32, z: f32, s, t| Corner { place: above + Vec3::new(x, 0.0, z), s, t, color: Color::WHITE };
        let corners = [
            corner(-10.0, 30.0, 0.0, 0.0),
            corner(10.0, 30.0, 1.0, 0.0),
            corner(10.0, 10.0, 1.0, 1.0),
            corner(-10.0, 10.0, 0.0, 1.0),
        ];
        let done = (
            game.draw_model(p.model.get(), above, angles, 1.5, Color::WHITE),
            game.light(above, 150.0, Color::new(1.0, 0.5, 0.2, 1.0)),
            p.pictures.get()[1] == 0 || game.polygon(p.pictures.get()[1], &corners),
        );
        if p.step.get() == 1 {
            p.step.set(2);
            p.say(game, "adding to the scene", done == (true, true, true), &done);
        }
    });
}

/// How high above a player's feet a knee is.
const KNEE: f32 = 14.0;

fn step(game: Game, p: &'static Probe, me: Entity, bot: Entity) {
    let n = p.step.get();
    // Until the scene was drawn, which steps on by itself.
    if n == 1 {
        if game.local_player().is_none() {
            p.due.set(game.time() + 200);
        }
        return;
    }
    p.step.set(n + 1);
    p.due.set(game.time() + 300);
    let (Some(state), Some(his)) = (game.state(me), game.state(bot)) else {
        return p.say(game, "both are in the match", false, &(me, bot));
    };
    let origin = state.vec3(StateField::Origin);
    let ahead = Vec3::ahead(Vec3::new(0.0, state.vec3(StateField::ViewAngles).y, 0.0));
    let say = |what: &str, good: bool, more: &dyn std::fmt::Debug| p.say(game, what, good, more);
    let wait = |milliseconds: i32| p.due.set(game.time() + milliseconds);
    match n {
        0 => {
            // SAFETY: a table of the game's.
            unsafe { (game.menus().close_all)() };
            let names = (game.player_name(me), game.player_name(bot), game.team(me), game.team(bot));
            let teams = (names.2.as_str(), names.3.as_str());
            say(
                "names and teams",
                !names.0.is_empty() && names.1.starts_with("bot") && teams == ("none", "none"),
                &teams,
            );
            say("who hosts", game.hosting() && game.local_player().is_none_or(|l| l == me), &game.local_player());
            let all: Vec<_> = game.all_players().collect();
            say("all players", all == [me, bot], &all);
        }
        2 => {
            let fields = (state.int(StateField::Health), state.int(StateField::Speed), state.int(StateField::Gravity));
            say("a state", fields == (100, 190, 800), &fields);
            let entity = game.entity_vec3(me, EntityField::Origin).unwrap_or_default();
            say("a place", (origin - entity).length() < 2.0 && origin.length() > 1.0, &origin);
            say("standing", state.int(StateField::Ground) == WORLD, &state.int(StateField::Ground));
            let view = (state.float(StateField::ViewHeight), p.last.borrow().view);
            let eye = view.1.map(|v| (v - origin).z);
            say("the view", view.0 == 60.0 && eye.is_some_and(|z| (z - 60.0).abs() < 4.0), &(view.0, eye));
            say("changing the score", game_score(game, me), &game.score(me));
            let (x, y) = game.on_screen(origin + ahead * 100.0 + Vec3::new(0.0, 0.0, 60.0)).unwrap_or_default();
            say("the world on the screen", (x - 320.0).abs() < 30.0 && (y - 240.0).abs() < 60.0, &(x, y));
        }
        3 => weapons(game, p, me),
        4 => entities(game, p, origin + ahead * 80.0 + Vec3::new(0.0, 0.0, 40.0)),
        5 => {
            let down = game.trace(origin + Vec3::new(0.0, 0.0, 30.0), origin - Vec3::new(0.0, 0.0, 100.0), me);
            let good = down.is_some_and(|t| t.entity == WORLD && t.normal.z > 0.7 && t.fraction < 0.5);
            say("a line to the ground", good, &down);
            let sounds = (game.sound("weap_bar_fire", me), game.sound_at("weap_bar_fire", origin));
            say("sounds", sounds == (true, true), &sounds);
            let effects = (
                game.effect("fx/explosions/grenade1.efx", origin + ahead * 300.0, Vec3::default()),
                game.effect("fx/nothing.efx", origin, Vec3::default()),
            );
            say("effects", effects == (true, false), &effects);
            // SAFETY: a table of the game's, with texts and places that live until it returns.
            let own = unsafe {
                let up = Vec3::new(0.0, 0.0, 1.0);
                (game.scene().effect)(c"fx/explosions/grenade1.efx".as_ptr(), origin + ahead * 200.0, up)
            };
            let there = (own, game.local_sound("weap_bar_fire"), game.shake(origin, 500.0, 0.3, 400));
            say("on this computer alone", there == (1, true, true), &there);
        }
        // The other one stands before the player, and is shot in the knee.
        6 => {
            let at = origin + ahead * 120.0;
            let turned = Vec3::new(0.0, state.vec3(StateField::ViewAngles).y + 180.0, 0.0);
            say("placing", game.place(bot, at, turned), &at);
            his.set_int(StateField::Health, 100);
        }
        7 => {
            let there = game.entity_vec3(bot, EntityField::Origin).unwrap_or_default();
            let far = there - origin;
            say("they are there", (far.length() - 120.0).abs() < 30.0, &far);
            *p.last.borrow_mut() = Last::default();
            // To the side, where a leg is and not the gap between the two.
            let side = Vec3::new(-ahead.y, ahead.x, 0.0) * 4.0;
            let start = there - ahead * 50.0 + side + Vec3::new(0.0, 0.0, KNEE);
            let garand = game.weapon("m1garand_mp").unwrap_or(0);
            say("shooting", game.shoot(me, garand, start, ahead, 40), &start);
            let last = p.last.borrow();
            let bullet = last.bullet;
            let leg = bullet.is_some_and(|b| b.0 == bot && (12..=17).contains(&b.2) && b.1 == 40);
            say("the bullet's way", leg, &bullet);
            let hit = last.damage.clone();
            let right = |h: &Told| {
                h.victim == bot
                    && h.attacker == me
                    && h.weapon == garand
                    && h.location.contains("leg")
                    && h.base == 40
                    && h.damage == (h.base as f32 * h.scale) as i32
                    && h.before == 100
                    && h.after == 100 - h.damage
                    && h.means == "MOD_RIFLE_BULLET"
            };
            say("a hit on the knee", hit.as_ref().is_some_and(right), &hit);
        }
        8 => {
            let hurt = Hurt {
                size: size_of::<Hurt>() as u32,
                victim: bot,
                attacker: me,
                inflictor: me,
                weapon: 0,
                damage: 30,
                flags: 0,
                means: c"MOD_PISTOL_BULLET".as_ptr(),
                hit_location: 0,
                point: Vec3::default(),
                direction: Vec3::default(),
            };
            let try_with = |hit: Option<i32>| {
                his.set_int(StateField::Health, 100);
                p.hit.set(hit);
                game.hurt(&hurt);
                his.int(StateField::Health)
            };
            let health = (try_with(None), try_with(Some(0)), try_with(Some(7)));
            say("hurting, cancelled and changed", health == (70, 100, 93), &health);
            his.set_int(StateField::Health, 100);
            p.last.borrow_mut().damage = None;
            let at = his.vec3(StateField::Origin) + ahead * 60.0 + Vec3::new(0.0, 0.0, 20.0);
            // The player stands 180 away, out of reach.
            game.explode(at, 120.0, 60.0, 10.0, me);
            let hit = p.last.borrow().damage.clone();
            say("an explosion", hit.as_ref().is_some_and(|h| h.victim == bot && h.damage > 5), &hit);
            let garand = game.weapon("m1garand_mp").unwrap_or(0);
            game.hurt(&Hurt { damage: 500, weapon: garand, ..hurt });
            let killed = p.last.borrow().killed.clone();
            let good = killed.as_ref().is_some_and(|k| k.0 == bot && k.1 == "MOD_PISTOL_BULLET" && k.2 == garand);
            say("a kill", good, &killed);
        }
        // The player walks, as usual and then twice as fast.
        9 => {
            // Where there is most room, for the player's box.
            let right = Vec3::new(ahead.y, -ahead.x, 0.0);
            let size = (Vec3::new(-16.0, -16.0, 18.0), Vec3::new(16.0, 16.0, 56.0));
            let room =
                |way: Vec3| game.trace_box(origin, origin + way * 400.0, size, me, 0).map_or(0.0, |t| t.fraction);
            let ways = [((127, 0), ahead), ((-127, 0), ahead * -1.0), ((0, 127), right), ((0, -127), right * -1.0)];
            let best = ways.iter().max_by(|a, b| room(a.1).total_cmp(&room(b.1))).map_or((127, 0), |w| w.0);
            p.way.set(best);
            p.start.set(origin);
            p.walks.set(true);
            wait(100);
        }
        10 => {
            p.start.set(origin);
            wait(400);
        }
        11 => {
            let usual = (origin - p.start.get()).length() / 0.4;
            p.speed.set(2.0);
            say("walking", (60.0..220.0).contains(&usual), &usual);
            p.start.set(Vec3::new(usual, 0.0, 0.0));
            wait(300);
        }
        12 => {
            let velocity = state.vec3(StateField::Velocity);
            let fast = Vec3::new(velocity.x, velocity.y, 0.0).length();
            let ahead = game.local_state().map(|s| s.vec3(StateField::Velocity).length()).unwrap_or_default();
            let ratio = fast / p.start.get().x.max(1.0);
            say("twice as fast, on both sides", ratio > 1.6 && (ahead - fast).abs() < 80.0, &(ratio, fast, ahead));
            p.speed.set(1.0);
            p.walks.set(false);
            game.hold(Button::Jump, true);
        }
        13 => {
            game.hold(Button::Jump, false);
            let up = p.last.borrow().jump;
            say("a jump", up > 100.0, &up);
            wait(1000);
        }
        14 => {
            game.hold(Button::Attack, true);
            wait(200);
        }
        15 => {
            game.hold(Button::Attack, false);
            let weapon = state.int(StateField::Weapon);
            let left = (game.weapon_name(weapon), state.ammo(weapon));
            say("a shot by hand", left.1.clip < 8, &left);
            wait(700);
            game.hold(Button::Melee, true);
        }
        16 => {
            game.hold(Button::Melee, false);
            let grenade = game.weapon("fraggrenade_mp").unwrap_or(0);
            let gave = (state.has_weapon(grenade), game.switch_weapon(me, grenade));
            say("a grenade in the hand", gave == (true, true), &gave);
            wait(1200);
        }
        17 => {
            game.hold(Button::Attack, true);
            wait(1500);
        }
        18 => {
            game.hold(Button::Attack, false);
            wait(1200);
        }
        19 => {
            let flies = p.last.borrow().launched;
            say("a grenade flies", flies > 0, &(flies, game.entity_text(flies, EntityField::ClassName)));
            wait(500);
        }
        20 => {
            say("a line for the player", game.tell(me, MessagePlace::Lines, "probe: \"a line\""), &());
            say("a large line", game.tell(me, MessagePlace::Bold, "probe: large"), &());
            say("waking a script", game.notify(me, "fod_probe_wakes"), &());
            say("sending", game.send_to_host(&[0, 1, 255]), &());
            game.run("probe_command one two");
            game.set_variable("fod_probe", "4.5");
            let v = (game.variable("fod_probe"), game.variable_text("fod_probe"), game.variable("fod_probe_no"));
            say("variables", v == (Some(4.5), "4.5".into(), None), &v);
            let later: &'static Cell<bool> = Box::leak(Box::default());
            game.later(move || later.set(true));
            game.later(move || p.say(game, "later", later.get(), &()));
            game.run("say probe says");
        }
        21 => {
            let messages = p.last.borrow().messages.clone();
            say("the lines arrive", messages.iter().any(|m| m.contains("probe: 'a line'")), &messages);
            let menu = (game.open_menu("viewmap"), game.in_menu());
            say("opening a menu", menu == (true, true), &menu);
        }
        22 => {
            let menu = (game.close_menu("viewmap"), game.in_menu());
            say("closing a menu", menu == (true, false), &menu);
        }
        23 => {
            let clock = game.call(game.address("BG_GetNumWeapons"), &[]).map(|v| v.whole);
            say("calling the game", clock == Some(game.weapon_count().into()), &clock);
            let none = game.call(game.address("BG_GetNumWeapons") + 4, &[Value::whole(1)]);
            say("calling the middle of a function", none.is_none(), &none);
        }
        _ => finish(game, p),
    }
}

fn game_score(game: Game, me: Entity) -> bool {
    // SAFETY: a table of the game's, with numbers only.
    let done = unsafe { (game.players().set_score)(me, 3, 1) != 0 };
    done && game.score(me) == Some((3, 1))
}

fn weapons(game: Game, p: &'static Probe, me: Entity) {
    let say = |what: &str, good: bool, more: &dyn std::fmt::Debug| p.say(game, what, good, more);
    let Some(state) = game.state(me) else { return };
    let garand = game.weapon("m1garand_mp").unwrap_or(0);
    let names = (game.weapon_count(), garand, game.weapon_name(garand), state.int(StateField::Weapon));
    say("weapons", names.0 > 10 && garand > 0 && names.2 == "m1garand_mp" && names.3 == garand, &names);
    let damage = game.weapon_number(garand, "damage");
    let time = game.weapon_number(garand, "fireTime");
    say("a weapon's numbers", damage.is_some_and(|d| d > 10.0) && time.is_some_and(|t| t < 5.0), &(damage, time));
    let set = (game.set_weapon_number(garand, "damage", 99.0), game.weapon_number(garand, "damage"));
    say("changing them", set == (true, Some(99.0)), &set);
    let words = (game.weapon_text(garand, "displayName"), game.weapon_file(garand, "damage"), damage);
    let file: Option<f64> = words.1.parse().ok();
    say("a weapon's words", !words.0.is_empty() && file == damage && file.is_some(), &words);
    state.set_ammo(garand, Ammo { clip: 8, reserve: 33 });
    let ammo = state.ammo(garand);
    say("ammunition", ammo == Ammo { clip: 8, reserve: 33 }, &ammo);
    let colt = game.weapon("colt_mp").unwrap_or(0);
    let before = state.has_weapon(colt);
    let took = (game.take_weapon(me, colt), state.has_weapon(colt));
    let gave = (game.give_weapon(me, colt), state.has_weapon(colt));
    say("taking and giving", before && took == (true, false) && gave == (true, true), &(before, took, gave));
    let animation = game.animation("pb_stand_alert");
    let name = animation.map(|a| game.animation_name(a)).unwrap_or_default();
    say("animations", name.eq_ignore_ascii_case("pb_stand_alert"), &(animation, name));
}

fn entities(game: Game, p: &'static Probe, at: Vec3) {
    let say = |what: &str, good: bool, more: &dyn std::fmt::Debug| p.say(game, what, good, more);
    let count = game.all_entities().count();
    say("things in the world", count > 20, &count);
    let Some(e) = game.spawn(at) else { return say("a new thing", false, &()) };
    let set = (
        game.set_entity_text(e, EntityField::ClassName, "script_model"),
        game.set_entity_text(e, EntityField::TargetName, "probe_thing"),
        game.set_entity_text(e, EntityField::Model, "xmodel/health_medium"),
        game.set_entity_text(e, EntityField::Model, "xmodel/there_is_none"),
        game.set_entity_int(e, EntityField::Health, 12),
        game.set_entity_vec3(e, EntityField::Angles, Vec3::new(0.0, 45.0, 0.0)),
        game.link(e),
    );
    say("setting its fields", set == (true, true, true, false, true, true, true), &set);
    let texts = [EntityField::ClassName, EntityField::TargetName, EntityField::Model].map(|f| game.entity_text(e, f));
    let good = texts == ["script_model", "probe_thing", "xmodel/health_medium"];
    say("reading them", good && game.entity_int(e, EntityField::Health) == Some(12), &texts);
    let place = game.entity_vec3(e, EntityField::Origin);
    say("its place", place == Some(at), &place);
    // SAFETY: a table of the game's, with a text that lives until it returns.
    let found = unsafe { (game.entities().find)(e - 1, c"script_model".as_ptr()) };
    say("finding it", found == e, &(found, e));
    let gone = (game.remove(e), game.exists(e), game.remove(0));
    say("removing it, and no player", gone == (true, false, false), &gone);
}

/// What must have happened by now.
const MUST: &[&str] = &[
    "ServerFrame",
    "MapStart",
    "PlayerConnect",
    "PlayerBegin",
    "PlayerSpawn",
    "PlayerDamage",
    "PlayerKilled",
    "PlayerThink",
    "Chat",
    "PlayerCommand",
    "Move",
    "MoveSpeed",
    "Jump",
    "Animation",
    "Fire",
    "Bullet",
    "Melee",
    "Launch",
    "Explosion",
    "Notify",
    "Frame",
    "View",
    "ViewWeapon",
    "SceneDraw",
    "HudDraw",
    "HudPart",
    "EntityEvent",
    "Message",
    "ServerCommand",
    "Sound",
    "MenuOpen",
    "MenuClose",
    "MenuDraw",
    "FileRead",
];

fn finish(game: Game, p: &'static Probe) {
    p.done.set(true);
    let told = p.told.borrow().clone();
    for (kind, [before, after]) in &told {
        game.log(&format!("       {kind}: {before} before, {after} after"));
    }
    let missing: Vec<_> = MUST.iter().filter(|k| !told.contains_key(**k)).collect();
    p.say(game, "every kind of event", missing.is_empty(), &missing);
    game.log(&format!("probe: {} good, {} bad", p.good.get(), p.bad.get()));
    if !game.switch("stay") {
        game.run("quit");
    }
}
