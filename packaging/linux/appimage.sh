#!/bin/bash
# Builds Friends of Duty for Linux and packs it as one file: target/FriendsOfDuty-x86_64.AppImage.
# Needs Rust, gcc, pkg-config, curl, squashfs-tools and the headers of ALSA and udev.
# It holds our programs and the mods that come with them only: nothing of the game, no keys and no licences.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")/../.."

triple=x86_64-unknown-linux-gnu
# The one build folder is used as it is; a release build is only ever made by the workflow, on a machine of its own.
profile=${FOD_PROFILE:-debug}
built=target/$triple/$profile
flags=""
[ "$profile" = release ] && flags=--release
# shellcheck disable=SC2086
cargo build $flags -p fod-launcher -p fod-updater -p fod-game -p fod-exporter -p fod-infinity -p fod-uo --target $triple

# The small program at the front of every AppImage, which opens the rest.
runtime=target/$triple/appimage-runtime
if [ ! -s "$runtime" ]; then
    curl -sSfL --proto '=https' -o "$runtime.new" \
        https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64
    mv "$runtime.new" "$runtime"
fi
echo "runtime: $(sha256sum "$runtime" | cut -d' ' -f1)"

# On a disk of Linux's own, as others do not keep who may run what.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root=$work/AppDir
mkdir -p "$root/usr/bin"
for p in fod-launcher fod-updater fod-game fod-exporter; do
    strip -o "$root/usr/bin/$p" "$built/$p"
done
# The game looks for them beside its program.
bash packaging/mods.sh "$built" "$root/usr/bin" linux
tr -d '\r' <packaging/linux/AppRun >"$root/AppRun"
tr -d '\r' <packaging/linux/friends-of-duty.desktop >"$root/friends-of-duty.desktop"
cp crates/fod-launcher/pictures/icon.png "$root/friends-of-duty.png"
ln -s friends-of-duty.png "$root/.DirIcon"
cp LICENSE "$root/"
chmod 755 "$root/AppRun" "$root"/usr/bin/*

mksquashfs "$root" "$work/files" -root-owned -noappend -no-progress -quiet -comp zstd -mkfs-time 0 >/dev/null
out=target/FriendsOfDuty-x86_64.AppImage
cat "$runtime" "$work/files" >"$work/out"
cp "$work/out" "$out"
chmod 755 "$out"
ls -la "$out"
