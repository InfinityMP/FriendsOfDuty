# Netplay

Playing Friends of Duty online on any network that has a `netplay.h` plugin. This mod knows none by name. `netplay.h` is
one small, neutral header (MIT): a network has one plugin for every game that takes it, and a game takes the plugin of
any network.

## Which plugin

1. The library that the environment variable `NETPLAY_PROVIDER` names. This is how a launcher brings its network along.
2. Otherwise the first library in this mod's folder `provider`.
3. Otherwise none, and the game plays on the local network, as always. So it does while nobody is signed in.

A plugin is a program that runs with the game. Use only one you trust.

## What goes through it

| In the game | In `netplay.h` |
|---|---|
| Find a match | `search`, answered with `rooms_found` |
| The room this computer keeps | `hosting`: the owner's name, the places, and the game's own words, deflated |
| Into a room, and every datagram after | `outbound` and `inbound`: the plugin gives each player an address of its own making |
| May this player come in? | `admit`: the name in the game must be the one the network vouches for |
| A player leaves or is put out | `left` |
| A room chosen in a launcher, or an invitation accepted | `join_room`: the game goes there by itself |
| Invite friends | `open_page("invite")` |
| A ranked match is over | `report`: every player's game reports the final scoreboard the host's game sent it |
| The Leaderboards menu | `scores`, answered with `scores_found`: everybody, the player's friends, or their own place |

Players meet only with the same version and the same mode (classic or United Offensive).

## Leaderboards

The game has one board, kept from ranked matches: the kills of a whole career, with the deaths beside them. The network
keeps it as `kills`, and decides which matches count. On a network with the Infinity SDK it is set up like this:

```toml
[[board]]
game = "friendsofduty"
id = "kills"
title = "Kills"
word = "players"
keep = "sum"
periods = ["ever", "month"]
least = 0
most = 500
```

A match that did not count says so on the menus. The host's game keeps the score, as it always did, so a host's game
changed to give everybody the same false numbers would still be believed. With this mod a ranked match begins once two
players are ready, where the game waited for half of the room's places.

## Not there yet

- The game's own list of friends has only those who are on the leaderboards.
- The player's name is taken when the game starts. Whoever signs in later plays under the new name after a restart.

`mods/infinity` does all this for one network. Only one of the two can carry the game's rooms at a time.
