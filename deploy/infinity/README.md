# Putting Friends of Duty on Infinity

What the services need for this game, ready to copy. Each step is made by Infinity's own infrastructure and Launcher,
with the owner's go. How the game uses them is in [mods/infinity/README.md](../../mods/infinity/README.md).

1. **Beholder**: `beholder-game.toml` is the game's entry in its `games.toml`. Beholder has had `friendsofduty` since
   2026-12-21, with `r6` where this one has `code`. Until `code` is in, rooms are listed without it: they can be found
   and joined by invitation, but not from the Infinity Launcher's list or by their code.
2. **Identity Provider**: add the line of `identity-game.toml`. Until then friends see the id, `friendsofduty`, not the
   name.
3. **The records server**: `fod-records-linux-x64` from the release, checked against its `SHA256SUMS` (built on Ubuntu
   24.04: glibc 2.39 or later), or `cargo build --release -p fod-records`. Install it as `/usr/local/bin/fod-records`
   with `fod-records.service` (a `friendsofduty` user, `/var/lib/friendsofduty`), and put a TLS proxy for
   `friendsofduty.infinitymp.dev` in front of `127.0.0.1:7310`. It needs nothing else: no UDP, since players meet
   through Beholder. Back it up with `fod-records backup <file> --db /var/lib/friendsofduty/records.db`, also while it
   runs; `export <gamertag>` and `delete <gamertag>` answer a player who asks. Until it is up, ranked matches play as
   always, and the game's Leaderboards menu says it cannot reach them.
4. **Privacy**: `privacy.md` is a draft for the network's privacy text. The owner approves it before records are kept.
5. **A release** of this repository, made on GitHub by its tag (`.github/workflows/release.yml`): the Launcher installs
   `friends-of-duty-windows-x64.zip` or `friends-of-duty-linux-x64.zip`, with their size and SHA-256 from the release's
   `SHA256SUMS`. Each holds the programs, the mods that come with them (`mods/infinity`, `mods/united-offensive`) and
   `VERSION`, which must be the Launcher's `version`: a room is shown only to players of the same release.
6. **The Launcher**: a `data/games/friendsofduty/` entry from `launcher/infinity.json` (fill in what is in capitals,
   and the sizes) and `launcher/recomplauncher.json`. Setup runs `fod-exporter build` on the player's package, licence
   and console keys into `{data}`; Play starts `fod-game` with the Infinity mod; `fod-launcher`, behind the caret, is
   the game's own front end (options, mods, United Offensive). It also needs the art (`cover`, `hero`, `logo`,
   `square`) and an `en.lang`, which are not in this repository. The Launcher's own session makes the commit there.

The records server's address is `https://friendsofduty.infinitymp.dev`, built into the game
(`mods/infinity/src/lib.rs`, `RECORDS`); `FOD_RECORDS` gives the game another one. A server of your own takes
`--url` with its own public address: players' tokens are made for it.
