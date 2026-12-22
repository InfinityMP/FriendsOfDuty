#!/bin/bash
# Lays out the mods that come with the game, as it looks for them beside its program: mods/<id>/mod.json and the mod's
# library. Only those of ours: Infinity (playing online) and United Offensive (the mode, which needs the player's own
# copy of it). Nothing of the game or of United Offensive is in them.
#
#   packaging/mods.sh <folder the libraries were built in> <folder mods/ goes into> <windows|linux>
#
# From the repository's root, after `cargo build -p fod-infinity -p fod-uo`.
set -euo pipefail
built=$1
to=$2
system=$3

for m in infinity:fod_infinity united-offensive:fod_uo; do
    id=${m%%:*}
    lib=${m##*:}
    case $system in
    windows) file=$lib.dll ;;
    linux) file=lib$lib.so ;;
    *) echo "no such system: $system" >&2 && exit 1 ;;
    esac
    mkdir -p "$to/mods/$id"
    tr -d '\r' <"mods/$id/mod.json" >"$to/mods/$id/mod.json"
    cp "$built/$file" "$to/mods/$id/$file"
done
