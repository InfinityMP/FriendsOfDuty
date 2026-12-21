# The settings file

Friends of Duty keeps what it has been told in one file, so that **our launcher is never the only way in**. Any other
launcher — the Infinity Launcher among them — may read it, write it, or ignore it and start the programs itself.

## Where it is

| | |
|---|---|
| Windows | `%APPDATA%\friends-of-duty\launcher.json` |
| Linux, Steam Deck | `$XDG_CONFIG_HOME/friends-of-duty/launcher.json`, or `~/.config/friends-of-duty/launcher.json` |

`fod-launcher --config <path>` reads another file instead.

## What is in it

```json
{
  "v": 1,
  "game": "/home/deck/Games/FriendsOfDuty/Game",
  "sources": {
    "pkg": "/home/deck/Games/Call Of Duty US.pkg",
    "raps": ["/home/deck/Games/UP0002-NPUB30065_00.rap"],
    "keys": "/home/deck/Games/ps3.keys"
  },
  "mods": [{ "path": "/home/deck/Games/mods/voices", "on": true }]
}
```

- **`v`** is the shape of the file. It is 1 today. A reader that finds a larger number should say so and stop rather
  than guess; a reader that finds a field it does not know should leave it alone and keep it when it writes.
- **`game`** is the folder `fod-exporter` made. The game is played from it, and the player's own settings and saves
  live in `user` inside it.
- **`sources`** are the player's own files, which the exporter only ever reads. They are named here so that a setup
  can be done again without asking for them twice. **They are never copied anywhere, and never sent anywhere.**
- **`mods`** is what the player has. What a mod may do is settled with the plugin ABI; until that lands this only
  records them, so nothing is lost when it arrives.

Everything is written whole or not at all: the file is written beside itself and then renamed, so another launcher
reading at the same moment never sees half of one.

## Choosing the files

The launcher looks in the usual folders first, so most people never choose anything. Where it has to ask, it uses
the system's own picker: Explorer on Windows, the desktop's own on Linux.

A Steam Deck in Game Mode has neither. There is no desktop behind the game, and its portal offers a screenshot and
a browser but no `org.freedesktop.portal.FileChooser`. So the launcher carries its own picker, used whenever a
controller is plugged in or no system picker can be reached. It is worked entirely with a thumb — cross opens or
takes, circle goes back, square shows every file, left and right swap between the folders offered by name and the
folder itself — and nothing has to be typed. The memory card and anything else plugged in are offered by name.

## Keeping it up to date

The launcher asks GitHub once every six hours whether a newer release is out, keeping the answer on disk in
between: sixty questions an hour are allowed from one address, and a houseful of Steam Decks shares one. If GitHub
will not answer it reads the release's own page instead, which says the same hashes.

Nothing is installed without the SHA-256 GitHub itself records for that file. The launcher does all the fetching
and all the checking, so the one program that can break an installation never touches the network: `fod-updater`
is handed a note of files that are already on the disk and already checked.

It never updates a copy the system looks after (`/usr`, `/opt`, a package), and `FOD_NO_UPDATE=1` turns it off
altogether. `FOD_UPDATE_REPO=owner/name` points it somewhere else, for a trial run.

Each file is moved aside to `<name>.old` before the new one takes its place, which is also the only way Windows
lets a program replace itself while it is running; if any one of them fails, every one of them is put back. The
one-file Linux build is replaced whole, and the updater is copied out of it first, because an AppImage stops
existing the moment the launcher ends.

## Starting the parts without our launcher

The three programs are beside each other, and inside the AppImage under `usr/bin`.

```
fod-exporter build --pkg <pkg> --rap <rap> --keys <keys> --out <folder> --progress json
fod-game --data <folder>
fod-launcher --play                      # the launcher's own short way in: plays and waits for the game
```

From the one AppImage file:

```
FriendsOfDuty-x86_64.AppImage            # the launcher
FriendsOfDuty-x86_64.AppImage --play     # straight into the game
FriendsOfDuty-x86_64.AppImage setup ...  # fod-exporter
FriendsOfDuty-x86_64.AppImage play ...   # fod-game
FriendsOfDuty-x86_64.AppImage update ... # fod-updater
```

`--play` waits for the game and ends when it does, so Steam and other launchers see how long it was played.

## What the exporter reports

`--progress json` writes one JSON object a line on its standard output. This is the whole of what a launcher needs,
and our own launcher reads nothing else:

| `type` | fields | means |
|---|---|---|
| `plan` | `steps`: `id`, `label`, `weight` | what it is about to do |
| `progress` | `step`, `index`, `of`, `done`, `total`, `unit`, `overall`, `text` | how far along; `overall` runs 0 to 1 |
| `warning` | `code`, `step`, `text` | something worth saying; it carries on |
| `error` | `code`, `step`, `input`, `text` | it stopped |
| `done` | `seconds`, `out` | it finished |

A line of another `type`, or a larger `v`, should be kept as text and shown, not treated as a fault. `fod-exporter
status --out <folder> --json` answers the same from outside while it runs.

A setup can be stopped at any moment and started again: it carries on from where it was.
