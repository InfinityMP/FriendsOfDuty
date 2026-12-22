//! For developers: deathmatches that play themselves. In a match this computer hosts, every player joins by themselves,
//! and every few seconds one of them is shot dead by another, in turn, through the game's own damage: the game counts
//! the kills and deaths as for any others. The dead come back by themselves, and the first to three kills wins. For trying what comes of them, such as the leaderboards, with nobody at the
//! controls. Start the game with `--mod mods/duel` on every computer of the match.

use fod_plugin::{Game, Hurt, StateField, Vec3, events};
use std::cell::Cell;

const SCRIPT: &str = "maps/mp/gametypes/dm.gsc";
/// The line of the script where the game's own developers once started their test players.
const BOTS: &str = "//\tthread addBotClients(); // For development testing";
/// What is added to it: the dead come back by themselves, the match ends soon, and each player who connects chooses a
/// team and a weapon.
const JOIN: &str = r#"
fod_duel()
{
	setCvar("scr_forcerespawn", "1");
	setCvar("scr_dm_scorelimit", "3");
	for(;;)
	{
		wait 1;
		players = getentarray("player", "classname");
		for(i = 0; i < players.size; i++)
		{
			if(isdefined(players[i].fod_duel))
				continue;
			players[i].fod_duel = true;
			players[i] thread fod_duel_join();
		}
	}
}

fod_duel_join()
{
	wait 2;
	self notify("menuresponse", game["menu_team"], "allies");
	wait 1;
	// A map takes only the weapons of its own army.
	rifle = "m1garand_mp";
	if(game["allies"] == "british")
		rifle = "enfield_mp";
	else if(game["allies"] == "russian")
		rifle = "mosin_nagant_mp";
	self notify("menuresponse", game["menu_weapon_allies"], rifle);
}
"#;
/// How often somebody is shot, in milliseconds of the match's clock.
const EVERY: i32 = 5000;

fn load(game: Game) -> Result<(), String> {
    let script = game.read_file(SCRIPT).ok_or("the script of deathmatch is not there")?;
    let script = String::from_utf8_lossy(&script).into_owned();
    if !script.contains(BOTS) {
        return Err("the script of deathmatch is not the one this was made for".into());
    }
    let script = script.replace(BOTS, "\tthread fod_duel();") + JOIN;
    if !game.replace_file(SCRIPT, script.as_bytes()) {
        return Err("the script of deathmatch could not be changed".into());
    }
    let (next, turn): (&'static Cell<i32>, &'static Cell<usize>) =
        (Box::leak(Box::default()), Box::leak(Box::default()));
    game.after(events::FRAME, move |_| {
        let now = game.time();
        if !game.hosting() || now < next.get() {
            return;
        }
        if now - next.get() > 10 * EVERY {
            // A new match: its clock started again.
            next.set(now + EVERY);
            return;
        }
        next.set(now + EVERY);
        let alive: Vec<_> = game
            .all_players()
            .filter(|p| game.team(*p) != "spectator")
            .filter(|p| game.state(*p).is_some_and(|s| s.int(StateField::Health) > 0))
            .collect();
        if alive.len() < 2 {
            return;
        }
        let n = turn.get();
        turn.set(n + 1);
        let (attacker, victim) = (alive[n % alive.len()], alive[(n + 1) % alive.len()]);
        let rifle = game.weapon("m1garand_mp").unwrap_or(0);
        game.hurt(&Hurt {
            size: size_of::<Hurt>() as u32,
            victim,
            attacker,
            inflictor: attacker,
            weapon: rifle,
            damage: 1000,
            flags: 0,
            means: c"MOD_RIFLE_BULLET".as_ptr(),
            hit_location: 0,
            point: Vec3::default(),
            direction: Vec3::default(),
        });
        game.log(&format!("duel: {} shot {}", game.player_name(attacker), game.player_name(victim)));
    });
    Ok(())
}

fod_plugin::plugin!(load);
