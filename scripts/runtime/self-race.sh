#!/bin/bash
# Race a built ISO without anyone at the controls and keep the picture:
# boots straight into a Time Attack (the editor's game patch, read from
# crates/gx-editor/src/direct.rs: stage 9, Blue Falcon), holds A through a
# Dolphin pipe pad (no steering: good for whatever lies on the first
# straight), and has Dolphin dump the frames to an .avi.
#
#   scripts/runtime/self-race.sh <iso built for slot 9> [seconds of driving, default 12]
#
# Prints the .avi's path. Frames: ffmpeg -ss <t> -t 1 -i <avi> -vf fps=10 out%03d.png
# (the race clock starts about 28 s into the file). The window opens on
# whichever workspace is in front; the owner's keyboard does not reach the
# game (the pad is the pipe). Needs GX_DOL or the default main.dol below.
set -euo pipefail
cd "$(dirname "$0")/../.."
ISO=$(realpath "$1"); DRIVE=${2:-12}
DOL=${GX_DOL:-$HOME/projects/fzero-gx-native/extracted/fzgx-us/sys/main.dol}
SERVER=${GX_GCMEM_SERVER:-$HOME/projects/fzero-gx-online/tools/gcmem-server.py}
DOLPHIN=${GX_DOLPHIN:-$HOME/.local/bin/fz-dolphin}
RUN=$PWD/retail/tmp/self-race; P=$RUN/profile
mkdir -p "$RUN"
[ -d "$P" ] || cp -r retail/runtime/profiles/kb-profile "$P"
mkdir -p "$P/Pipes" "$P/GameSettings"
[ -p "$P/Pipes/gx" ] || mkfifo "$P/Pipes/gx"
printf '[GCPad1]\nDevice = Pipe/0/gx\nButtons/A = `Button A`\nButtons/Start = `Button START`\nMain Stick/Up = `Axis MAIN Y +`\nMain Stick/Down = `Axis MAIN Y -`\nMain Stick/Left = `Axis MAIN X -`\nMain Stick/Right = `Axis MAIN X +`\n' > "$P/Config/GCPadNew.ini"
python3 - "$P/GameSettings/GFZE01.ini" <<'PY'
import re, sys
s = open('crates/gx-editor/src/direct.rs').read()
words = [int(x, 16) for x in re.findall(r'0x[0-9A-Fa-f]{8}', re.search(r'const CODE: \[u32; 96\] = \[(.*?)\];', s, re.S).group(1))]
assert len(words) == 96
name = re.search(r'pub const NAME: &str = "(.*?)";', s).group(1)
base, hook = 0x80002100, 0x8001AF64
lines = [f"0x{base + 4 * i:08X}:dword:0x{w:08X}" for i, w in enumerate(words)]
lines.append(f"0x{hook:08X}:dword:0x{0x48000000 | ((base - hook) & 0x03FFFFFC):08X}")
open(sys.argv[1], 'w').write("[OnFrame]\n" + name + "\n" + "\n".join(lines) + "\n[OnFrame_Enabled]\n" + name + "\n")
PY
STAMP=$(date +%s); find "$P/Dump/Frames" -name '*.avi' -delete 2>/dev/null || true
setsid nohup python3 "$SERVER" --port "${GX_PORT:-8780}" --read-only --dolphin "$DOLPHIN" --iso "$ISO" --dol "$DOL" -- -u "$P" -C Dolphin.Debug.JitFloatingPointOff=True -C Dolphin.Movie.DumpFrames=True > "$RUN/server-$STAMP.log" 2>&1 < /dev/null &
SERVER_PID=$!
for _ in $(seq 60); do grep -q "dolphin pid" "$RUN/server-$STAMP.log" && break; sleep 1; done
DOLPHIN_PID=$(grep -o 'dolphin pid [0-9]*' "$RUN/server-$STAMP.log" | grep -o '[0-9]*')
sleep 22
timeout 5 bash -c "printf 'PRESS A\n' > '$P/Pipes/gx'" || echo "the pipe pad did not take the press" >&2
sleep "$DRIVE"
kill "$DOLPHIN_PID"; sleep 2; kill "$SERVER_PID" 2>/dev/null || true
find "$P/Dump/Frames" -name '*.avi' | head -1
