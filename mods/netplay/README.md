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

Players meet only with the same version and the same mode (classic or United Offensive).

## Not there yet

- Leaderboards, and what the Infinity mod does for them (matches that count when the players agree). The game's own boards
  open, and are empty.
- The game's own list of friends stays empty.
- The player's name is taken when the game starts. Whoever signs in later plays under the new name after a restart.

`mods/infinity` does all this for one network. Only one of the two can carry the game's rooms at a time.
