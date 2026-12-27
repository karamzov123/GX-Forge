#!/usr/bin/env python3
"""Rebuild a gx-forge course pack (.fzcourse) from your own F-Zero GX disc.

A reference reader for the format in docs/wiki/course-packs.md, with no
dependencies beyond Python 3.9's standard library, for apps that want to take
packs without gx-forge (for example a launcher that prepares the game
from the player's disc).

    apply-course-pack.py PACK.fzcourse --iso "F-Zero GX (USA).iso" --out DIR

writes each file the pack replaces under DIR (DIR/stage/COLI_COURSE09.lz, ...),
compressed with AV LZ as the game reads it. Every base file is checked against
the pack's SHA-1 before it is read, and every rebuilt file against its own.
--check rebuilds and checks without writing. Exit status 0 when every file
rebuilt; 1 with a line saying why when one did not.

CC0-1.0 (public domain), like the rest of gx-forge.
"""

import argparse
import base64
import hashlib
import json
import os
import re
import struct
import sys

FORMAT, VERSION, GAME = "fzcourse", 1, "GFZE01"
MAX_PACK = 256 << 20
MAX_FILE = 64 << 20
SAFE_PATH = re.compile(r"(stage|enemy_line|bg)(/[A-Za-z0-9_.-]+)+")


def fail(message):
    print(message, file=sys.stderr)
    sys.exit(1)


# --- the disc ---------------------------------------------------------------

def disc_files(iso):
    """{path: (offset, size)} from a plain GameCube image's FST."""
    iso.seek(0x1C)
    if struct.unpack(">I", iso.read(4))[0] != 0xC2339F3D:
        fail("not a plain GameCube disc image")
    iso.seek(0x424)
    fst_offset, fst_size = struct.unpack(">II", iso.read(8))
    iso.seek(fst_offset)
    fst = iso.read(fst_size)
    count = struct.unpack_from(">I", fst, 8)[0]
    strings = count * 12
    files, dirs = {}, [(count, "")]
    for i in range(1, count):
        while dirs and i >= dirs[-1][0]:
            dirs.pop()
        head, a, b = struct.unpack_from(">III", fst, i * 12)
        start = strings + (head & 0xFFFFFF)
        name = fst[start:fst.index(b"\0", start)].decode("latin-1")
        path = dirs[-1][1] + name if dirs else name
        if head >> 24 & 1:
            dirs.append((b, path + "/"))
        else:
            files[path] = (a, b)
    return files


# --- AV LZ (Amusement Vision LZSS) -------------------------------------------

RING, RING_START, MIN_MATCH, MAX_MATCH = 0x1000, 0xFEE, 3, 18


def lz_decompress(data):
    payload, size = struct.unpack_from("<II", data, 0)
    end = payload + 8
    if end > len(data):
        raise ValueError("LZ header says more bytes than there are")
    ring = bytearray(RING)
    pos, src, flags, out = RING_START, 8, 0, bytearray()
    while True:
        flags >>= 1
        if not flags & 0x100:
            if src >= end:
                break
            flags = data[src] | 0xFF00
            src += 1
        if flags & 1:
            if src >= end:
                break
            b = data[src]
            src += 1
            out.append(b)
            ring[pos] = b
            pos = (pos + 1) & 0xFFF
        else:
            if src + 1 >= end:
                break
            b0, b1 = data[src], data[src + 1]
            src += 2
            off = b0 | ((b1 << 4) & 0xF00)
            for k in range((b1 & 0xF) + MIN_MATCH):
                b = ring[(off + k) & 0xFFF]
                out.append(b)
                ring[pos] = b
                pos = (pos + 1) & 0xFFF
        if len(out) > size:
            break
    if len(out) != size:
        raise ValueError("LZ stream decodes to another size than its header says")
    return bytes(out)


def lz_compress(data):
    """The same minimum-size parse as gx-forge's (gx_formats::lz::compress),
    so the output is byte for byte the pack's lz_sha1."""
    n = len(data)
    lengths, positions = [0] * n, [0] * n
    head = {}
    for i in range(n - MIN_MATCH + 1):
        limit = min(MAX_MATCH, n - i)
        key = data[i:i + 3]
        cands = head.setdefault(key, [])
        best = 0
        for p in reversed(cands):
            if i - p >= RING:
                break
            l = 0
            while l < limit and data[p + l] == data[i + l]:
                l += 1
            if l > best:
                best, positions[i] = l, p
                if l == limit:
                    break
        if best >= MIN_MATCH:
            lengths[i] = best
        cands.append(i)
    cost, take = [0] * (n + 1), [1] * n
    for i in range(n - 1, -1, -1):
        best, best_take = cost[i + 1] + 9, 1
        for k in range(MIN_MATCH, lengths[i] + 1):
            c = cost[i + k] + 17
            if c < best:
                best, best_take = c, k
        cost[i], take[i] = best, best_take
    out = bytearray(8)
    flag_pos = len(out)
    out.append(0)
    flags = nflag = i = 0
    while i < n:
        step = take[i]
        if step >= MIN_MATCH:
            r = (positions[i] + RING_START) & 0xFFF
            out.append(r & 0xFF)
            out.append(((r >> 4) & 0xF0) | (step - MIN_MATCH))
        else:
            flags |= 1 << nflag
            out.append(data[i])
        i += step
        nflag += 1
        if nflag == 8:
            out[flag_pos] = flags
            flags = nflag = 0
            flag_pos = len(out)
            out.append(0)
    if nflag:
        out[flag_pos] = flags
    else:
        del out[flag_pos:]
    struct.pack_into("<II", out, 0, len(out) - 8, n)
    return bytes(out)


# --- the pack ---------------------------------------------------------------

def fingerprint(pack):
    text = "%s %d\ncourse %d\n" % (FORMAT, VERSION, pack["course"])
    text += "".join("%s %s\n" % (f["path"], f["sha1"]) for f in pack["files"])
    return hashlib.sha1(text.encode()).hexdigest()


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("pack")
    ap.add_argument("--iso", required=True, help="your F-Zero GX (USA) disc image")
    ap.add_argument("--out", help="folder to write the files into")
    ap.add_argument("--check", action="store_true", help="rebuild and check, write nothing")
    args = ap.parse_args()
    if not args.check and not args.out:
        fail("say where the files go (--out DIR), or --check")
    if os.path.getsize(args.pack) > MAX_PACK:
        fail("the pack is larger than 256 MiB")
    with open(args.pack, "rb") as f:
        pack = json.load(f)
    if (pack.get("format"), pack.get("version"), pack.get("game")) != (FORMAT, VERSION, GAME):
        fail("not a %s %d pack for %s" % (FORMAT, VERSION, GAME))
    if pack.get("fingerprint") != fingerprint(pack):
        fail("the pack's fingerprint does not match its files")
    with open(args.iso, "rb") as iso:
        table = disc_files(iso)
        bases = []
        for base in pack["base"]:
            if base["path"] not in table:
                fail("the disc has no %s" % base["path"])
            offset, size = table[base["path"]]
            iso.seek(offset)
            raw = iso.read(size)
            if hashlib.sha1(raw).hexdigest() != base["sha1"]:
                fail("%s on this disc is not the one the pack was made from" % base["path"])
            bases.append(lz_decompress(raw) if base["path"].endswith(".lz") else raw)
    for file in pack["files"]:
        path = file["path"]
        # Only plain paths that are files of the disc: a rebuilt
        # file always lands inside --out.
        if (file["size"] > MAX_FILE or not SAFE_PATH.fullmatch(path)
                or any(seg in (".", "..") for seg in path.split("/")) or path not in table):
            fail("%s: not a file a pack may write (only files of the disc's stage, enemy_line and bg folders)" % path)
        out = bytearray()
        for part in file["parts"]:
            if "copy" in part:
                src = bases[part["copy"]]
                at, n = part["at"], part["len"]
                if at + n > len(src):
                    fail("%s: a part reads past the end of its base file" % path)
                out += src[at:at + n]
            else:
                out += base64.b64decode(part["data"])
            if len(out) > file["size"]:
                fail("%s: longer than its size" % path)
        if len(out) != file["size"] or hashlib.sha1(out).hexdigest() != file["sha1"]:
            fail("%s did not rebuild to its SHA-1" % path)
        written = lz_compress(bytes(out)) if file["lz"] else bytes(out)
        same = file.get("lz_sha1") in (None, hashlib.sha1(written).hexdigest())
        print("%s  %d bytes  sha1 %s%s" % (path, len(out), file["sha1"], "" if same else "  (compressed differently from gx-forge: races the same)"))
        if not args.check:
            target = os.path.join(args.out, *path.split("/"))
            base = os.path.realpath(args.out)
            if os.path.commonpath([os.path.realpath(target), base]) != base:
                fail("%s: would be written outside %s" % (path, args.out))
            os.makedirs(os.path.dirname(target), exist_ok=True)
            with open(target, "wb") as f:
                f.write(written)
    print("%s: course %d \"%s\", fingerprint %s" % (args.pack, pack["course"], pack["name"], pack["fingerprint"]))


if __name__ == "__main__":
    main()
