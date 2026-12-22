<div align="center">

<img src="assets/logo.png" alt="Friends of Duty" width="420">

### Play it again. On your own machine.

**The multiplayer of Call of Duty Classic (PlayStation 3), recompiled into a native program**<br>
for Windows, Linux and the Steam Deck, built on your computer from your own copy of the game.<br>
All of it is Rust.

<br>

[![Latest release](https://img.shields.io/github/v/release/InfinityMP/FriendsOfDuty?style=for-the-badge&logo=github&label=release&color=1553FA)](https://github.com/InfinityMP/FriendsOfDuty/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/InfinityMP/FriendsOfDuty/total?style=for-the-badge&color=00B4D8)](https://github.com/InfinityMP/FriendsOfDuty/releases)
[![License: GPL-3.0-or-later](https://img.shields.io/github/license/InfinityMP/FriendsOfDuty?style=for-the-badge&color=7B61FF)](LICENSE)
[![Stars](https://img.shields.io/github/stars/InfinityMP/FriendsOfDuty?style=for-the-badge&color=F5A623)](https://github.com/InfinityMP/FriendsOfDuty/stargazers)

![Windows](https://img.shields.io/badge/Windows-x64-0078D4?style=flat-square&logo=windows&logoColor=white)
![Linux](https://img.shields.io/badge/Linux%20%26%20Steam%20Deck-x64-1A9FFF?style=flat-square&logo=linux&logoColor=white)
![Vulkan](https://img.shields.io/badge/Vulkan-through%20wgpu-A41E22?style=flat-square&logo=vulkan&logoColor=white)
![Rust](https://img.shields.io/badge/all%20of%20it-Rust-B7410E?style=flat-square&logo=rust&logoColor=white)

**[Download](https://github.com/InfinityMP/FriendsOfDuty/releases/latest)** ·
**[What you need](docs/KEYS.md)** ·
**[For other launchers](docs/CONFIG.md)** ·
**[Report a bug](https://github.com/InfinityMP/FriendsOfDuty/issues/new)**

</div>

> [!IMPORTANT]
> **Friends of Duty carries nothing of the game.** No code, no data, no key, no licence — a test checks every
> committed file, and the release workflow refuses to publish if anything of the game appears. You build your own
> copy, on your own machine, from the package and licence you already own. We will not help you find them, and we
> will not accept them in an issue.

> [!NOTE]
> An independent, open-source project, **not made, approved or supported by Activision, Infinity Ward or Sony**.
> It never contacts their servers. All trademarks belong to their owners.

> **Local play works today, and online play on Infinity is in beta.**

## Contents

- [What it looks like](#what-it-looks-like)
- [Get started](#get-started)
- [Where it stands](#where-it-stands)
- [Controls](#controls)
- [How it works](#how-it-works)
- [Driving it from another launcher](#driving-it-from-another-launcher)
- [Build it yourself](#build-it-yourself)
- [Licence](#licence)

## What it looks like

The launcher asks for your files, has the recompiler build the game while it shows how far along it is, and then
plays it.

<img src="assets/launcher-files.png" alt="The launcher asking for the game's package, a licence and the console keys" width="100%">

It looks in the usual folders first, so most people never have to choose anything. Where it does have to ask it uses
the system's own picker — Explorer on Windows, the desktop's own on Linux. **A Steam Deck in Game Mode has neither**:
there is no desktop behind the game, and its portal offers no file chooser at all. So the launcher carries its own,
worked entirely with a thumb, with the memory card offered by name and nothing to type.

<img src="assets/launcher-picker.png" alt="The launcher's own file picker, driven with a controller" width="100%">

Building the game takes seconds, reports every step, and can be stopped and carried on later without losing what is
already done.

<img src="assets/launcher-working.png" alt="The recompiler building the game, with a progress bar and a log" width="100%">

<img src="assets/launcher-ready.png" alt="The launcher ready to play" width="100%">

## Get started

You need three things of your own, none of which come with Friends of Duty:

| | |
|---|---|
| **The game's package** | the `.pkg` you already own |
| **Your licence** | the matching 16-byte `.rap` |
| **The console's keys** | a text file — [the format is written down here](docs/KEYS.md) |

### Windows

Download `friends-of-duty-windows-x64.zip` from [the latest release][latest], unzip it anywhere you can write to,
and run **`fod-launcher.exe`**. It will ask for your three files and do the rest.

### Linux and the Steam Deck

Download **`FriendsOfDuty-x86_64.AppImage`** from [the latest release][latest] — one file, nothing to install.

```sh
chmod +x FriendsOfDuty-x86_64.AppImage
./FriendsOfDuty-x86_64.AppImage
```

On a Deck, copy it over, add it to Steam as a non-Steam game, and it opens the launcher in Game Mode. Setting the
game up takes seconds there, and a match holds 60 pictures a second.

[latest]: https://github.com/InfinityMP/FriendsOfDuty/releases/latest

### Playing with others

**Online, through Infinity.** Started from the Infinity Launcher, signed in with your Infinity account, the game
plays online with the Infinity mod that comes with it ([`mods/infinity`](mods/infinity/README.md)): Play Online finds
rooms of players anywhere, through any router, on an encrypted line, and every name is the player's Infinity
gamertag. Invite Friends in a lobby invites your Infinity friends, and their invitations show on your menus. Ranked
matches keep the game's leaderboards on Infinity, and begin once two players are ready.

**On a local network**, without the mod: everybody chooses Play Online and the same kind of match. The first makes a
room and the others find it; when everybody is ready, the match begins. Each player gets a made-up name, which can be
changed in `user/name.txt` beside the game. Your system may ask once whether the program may use the network. **What
goes between the computers on a local network is not encrypted.**

### Keeping it up to date

The launcher checks for a newer release by itself and offers it. Nothing is installed without the SHA-256 that
GitHub records for that file, every file is moved aside before being replaced, and if any part of an update fails
the whole of it is put back. It never touches a copy your system's package manager looks after, and
`FOD_NO_UPDATE=1` turns it off.

## Where it stands

| | |
|---|---|
| Reading the game's package, licence and programs | done |
| Finding every function and jump table of the multiplayer program | done |
| Turning them into native code | done, and checked against an interpreter |
| Running that code: memory, threads, the console's own functions | done for what the menus and a match have asked for |
| Graphics (Vulkan through wgpu), sound, controllers, keyboard and mouse | menus and matches on the maps tried so far |
| Button pictures for keyboard, Xbox, PlayStation and Nintendo; options over the game | done |
| The launcher: your files, setting up, and Play | done; options and mods not yet |
| Keeping itself up to date | done |
| Local network: finding each other, lobbies, matches | works between copies on one computer; two machines not tried yet |
| Plugins: a public ABI for code and file mods | done |
| Online on Infinity: rooms, encrypted lines, friends, invitations, leaderboards | beta: two players tried on one computer |
| Voices | not started |

## Controls

| | Playing | In a menu |
|---|---|---|
| WASD, arrows | WASD walks | moves the choice |
| Mouse | aims; left fires, right looks down the sights | left uses what it points at, right is circle |
| Enter, Space | Space jumps | cross |
| Escape, Backspace | Escape opens the menu | circle |
| C, Z or Ctrl | crouch, lie down | |
| Q, E · R · F · V or Shift | lean · reload · use · hit | |
| 1, 2, 3 · 4 or G · 5 | first gun, second gun, pistol · grenade · smoke grenade | |
| Wheel | next or previous weapon | |
| Tab | scores | |

**F1**, or START and SELECT together, opens the options: picture, sound, mouse speed (1.00 is the console's own),
button pictures and every key. **F2**, or both sticks pressed, shows how well the game runs. **F3** and **F4** vote.
**F12** writes a picture to `user/pictures`. A click gives the mouse to the game and **F10** takes it back.
**F11** fills the screen. Controllers work as they did on the console.

## How it works

Friends of Duty is four small programs that know as little about each other as possible.

| | |
|---|---|
| **`fod-launcher`** | the window: your files, the setting up, Play. It links none of the recompiler — it starts the exporter and reads what it reports, exactly as any other launcher would |
| **`fod-exporter`** | reads your package and licence and turns the game's PowerPC code into native code |
| **`fod-game`** | runs it: memory, threads, the console's own functions, Vulkan, sound, controls |
| **`fod-updater`** | puts a new version in place once the launcher has let go of its own files |

The exporter can be stopped at any moment and carries on where it was.

```sh
fod-exporter build --pkg game.pkg --rap licence.rap --keys ps3.keys --out folder
fod-game --data folder --map mp_carentan
```

## Driving it from another launcher

Everything the launcher settles goes in one small file that **any other launcher may read, write, or ignore while
starting the programs itself**. What is in it, what the exporter reports as it works, and how to start each part on
your own are all written down in **[docs/CONFIG.md](docs/CONFIG.md)**.

```sh
fod-exporter build --pkg ... --rap ... --keys ... --out ... --progress json
```

One JSON object a line: what it plans to do, how far along it is, anything worth saying, and how it ended.

## Build it yourself

```sh
cargo test --workspace
```

The toolchain is pinned in `rust-toolchain.toml`. **The tests need nothing of the game**; the few that do are marked
`ignored` and read `FOD_PKG`, `FOD_KEYS` and `FOD_RAP`.

For the one-file Linux build:

```sh
packaging/linux/appimage.sh
```

## Licence

[GPL-3.0-or-later](LICENSE).
