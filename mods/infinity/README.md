# Infinity: playing online

The base game plays on the local network only. This mod, which comes with the game, takes its rooms online through
Infinity:

- the room a player keeps is listed on **Beholder**, Infinity's list of rooms;
- a player who wants in gets a path to the host from Beholder, punched through both routers, or through Beholder's
  relay when that fails;
- every datagram between them goes on an **encrypted line** that only the two can read;
- every name in a room is the player's **Infinity gamertag**, proven by a token from the Identity Provider that the host
  checks before the game hears of the player;
- the game's **friends** are the player's Infinity friends: the lobby's Invite Friends sends them an invitation, and an
  invitation from one of them shows on the menus, ready to join;
- the game's **leaderboards** are Friends of Duty's own on Infinity (`fod-records`), kept from ranked matches as the
  console kept them, and a match counts only when its players' games agree on the final scoreboard;
- a room has a short **code**, which friends see in the player's Infinity presence and the Infinity Launcher lists, and
  a game the Launcher starts with one goes into that room.

The game itself does not change: its menus, lobbies and matches work as on the local network. The mod is a plugin like
anybody's, on the game's Rooms table (`abi::Rooms`, `abi::Provider`), and the base game has no Infinity code.

Built on NobodyPlaysLonelyNow by anarqz, https://github.com/InfinityMP/NobodyPlaysLonelyNow

## Using it

The player signs in once, in the Infinity Launcher. The mod reads that sign-in (`accounts.dat`, shared by every
Infinity game) and never writes it. Without one it does not load, and the game plays on the local network as before.

It is turned on like any mod, in the player's `user/mods.json`:

```json
{ "mods": { "infinity": { "on": true } } }
```

or for one run with `fod-game --mod <folder of this mod>`. Its library, `fod_infinity.dll` or `libfod_infinity.so`,
goes in this folder or beside the game.

With it on, only players on Infinity can be found or come in: the local network is not searched, and nothing reaches the
game that did not come on a line.

| Setting | |
|---|---|
| `INFINITY_ACCOUNTS_DIR` | Another folder for `accounts.dat` (the Launcher reads the same one) |
| `INFINITY_IDENTITY` | Another Identity Provider, such as one on this computer |
| `FOD_BEHOLDER` | Another Beholder |
| `FOD_RECORDS` | Another records server, or `off` for none |
| `FOD_INFINITY_JOIN` | A room's code: the game offers to join it once its menus show (the Infinity Launcher sets it) |
| `BEHOLDER_FORCE_RELAY=1` | Joins skip punching and go through the relay (Beholder's own) |

## How it works

**A room.** When the game opens a room, the mod makes a new X25519 key for it and lists the room on Beholder as the
game `friendsofduty`: the owner's gamertag, the version (the release, as the Infinity Launcher knows it: only the same
is shown or let in), the players and places, and in `meta` the key (`key`), the room's code (`code`) and what the game
says about the room, deflated, in `r0` to `r5`: the mode (Classic or United Offensive) first, and only rooms of the
player's own mode are shown. A room the game says is hidden is listed but not shown, except to a player who asks for it
by its code. Rooms the player's own name listed are never shown to them, not even one left from a game that was stopped.

The code is eight letters and digits made from the room's key, so nobody can choose it: `0`/`O` and `1`/`I`/`L` are
the same. While the player is in a room, their Infinity presence says they play Friends of Duty, in the room
`https://<code>.friendsofduty.invalid`, which only names it. A Beholder without the `code` rule refuses the listing:
the mod lists the room again without it, and it can then be found and joined by invitation, but not by its code.

**Friends.** The game's friend list is the player's Infinity friends. The lobby's Invite Friends opens the mod's own
menu (the console's screen is not there): one friend, or all of them, are sent the room's code through the Identity
Provider. An invitation that comes in shows on the menus, from whom, and Join takes the player into that room: the mod
answers the game's next search with that room only, so it goes through the game's own Player Match.

**Leaderboards.** The console kept a player's career on its servers from ranked matches: kills as the score, and
deaths beside them. The mod keeps it on Friends of Duty's records server (`crates/fod-records`), and a match counts only
when its players agree on it:

1. When a match is over (its players move as in the intermission), the host's mod gives it a random id and sends the
   final scoreboard, every player's score and deaths, to the mod on each player's game, in the game's own commands.
2. When the game records the ranked match, ten seconds later, each player's mod reports that scoreboard to the records
   server (`POST /v1/matches`), with a token of the player's whose audience is that server. A game that leaves before
   the end has no final scoreboard, and reports nothing.
3. The server waits until everybody on the scoreboard has reported, or 90 seconds. A player's line counts only when more
   than half of the other players who reported give the same numbers: their own report never counts for it, and in a
   match of two the other's is enough. Only players the other reports name have a say.
4. Each mod asks what became of its player's line (`GET /v1/matches/<id>`). One that did not count says so on the
   menus: "This match didn't count: its final score couldn't be confirmed." That is so whether the others gave other
   numbers or too few of them reported.

So a game changed to report more kills for its own player gains nothing. The host's game keeps the score, as it always
did, so a host's game changed to give everybody the same false numbers would still be believed. The server keeps the
scoreboards in memory only, until a few minutes after the match is decided, and adds what counted to each career: no
more than 500 kills or deaths from one match. The game's Leaderboards menu reads the careers back: everybody, the
player's friends, and the player's own place.

A ranked match waited for half of the room's places to be ready, four of eight. With the mod it begins once two
players are ready, as a Player Match does: a leaderboard should not need more players than are on at one time. That is
the only rule of the game's the mod changes.

**Joining.** The game asks for a room it found at an address the mod made up (`100.64.0.0/10`). The mod asks Beholder
for a path to the host and the Identity Provider for a token for that room: the token's audience is made from the room's
key, so a host that saw it cannot use it anywhere else. When the path is there it says hello:

| Datagram | First byte | What is in it |
|---|---|---|
| Hello | `E1` | version, the joiner's line number, a new X25519 key; sealed for the room: build digest, token |
| Welcome | `E2` | both line numbers, the host's new key, and a seal that proves the host has the room's key |
| Refused | `E4` | why, sealed so that only that joiner can check it came from the host |
| Data | `E3` | the line, a number never used twice, and a datagram of the game's (or a piece of one), sealed |

The two keys of the line, one each way, come from all three key exchanges and a digest of the whole hello, so the line
belongs to that token. Data is ChaCha20-Poly1305; a number is taken once, within a window of 1024. No datagram on the
wire is over 1200 bytes: longer ones go in pieces. None starts with Beholder's `B`, and none looks like STUN.

**The host's door.** Hellos are read only from addresses Beholder introduced, and only while the room is open. The
host checks the build, then the token: the Identity Provider's signature, the room, the time, the gamertag. Then the
game hears of the player, from an address of the mod's making, and lets them in only by the name the token gives. A
player the host kicks is refused by account for as long as the room is open. When a line ends, either side says so on
it, and the other knows at once.

## Trying it on one computer

Two games on one computer, each with its own Infinity account, need an Identity Provider of their own: Infinity's own
takes no made-up accounts, and is never used for trying. With one on `127.0.0.1` (NobodyPlaysLonelyNow's `server
identity`), `examples/test_account.rs` writes a sign-in for each:

```text
cargo run -p fod-infinity --features issuer --example test_account -- <folder> http://127.0.0.1:7998 <name> <pin>
set INFINITY_ACCOUNTS_DIR=<folder>
set INFINITY_IDENTITY=http://127.0.0.1:7998
set FOD_RECORDS=http://127.0.0.1:7310
fod-game --data <game> --user <a folder for each> --mod mods\infinity
```

with `fod-records --db <file> --url http://127.0.0.1:7310 --identity http://127.0.0.1:7998` for the leaderboards.
`mods/duel` plays a deathmatch by itself on both: every few seconds one player shoots another, and the first to three
kills wins, so a ranked match ends with kills and deaths to keep.

The meeting alone, without a game:

`examples/meet.rs` is a host and a joiner that meet as two games would, with a made-up Identity Provider and no game:

```text
set BEHOLDER_GAMES=<a games.toml with the entry below>
set BEHOLDER_BIND=127.0.0.1:7171
beholder
cargo run -p fod-infinity --example meet -- host http://127.0.0.1:7171
cargo run -p fod-infinity --example meet -- join http://127.0.0.1:7171 <the address the host printed>
```

For the relay: run `beholder-relay` on `127.0.0.1`, give Beholder `BEHOLDER_RELAY_ADDR` and its key, set
`MEET_BIND=127.0.0.1:0` for both, and `BEHOLDER_FORCE_RELAY=1` for the joiner.

## What Beholder needs

The game has to be in Beholder's `games.toml`. This is done only by the Infinity infrastructure, with the owner's go:

```toml
[[game]]
id = "friendsofduty"
title = "Friends of Duty"
kind = "room"
max_capacity = 64          # the most places a room says it has (the mod says at most 64)
version = "exact"          # <version>+<mode>: a room is one release and one mode
[game.meta]
key = "string"             # the room's X25519 key for the encrypted line
code = "string"            # the room's code: friends and the Infinity Launcher join by it
r0 = "string"              # r0 to r5: the mode and what the game says about the room, deflated
r1 = "string"
r2 = "string"
r3 = "string"
r4 = "string"
r5 = "string"
```

Beholder takes at most eight keys of `meta`. The Identity Provider names the game for friends with a line in its
`[games]`: `friendsofduty = "Friends of Duty"`. Both, and the records server, are in `deploy/infinity`.

## Credits

`account.rs`, `token.rs`, `identity.rs` and `http.rs` are adapted from Overbright's `ob-infinity` (GPL-3.0-or-later).
Beholder's client library is MIT.
