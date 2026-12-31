#!/usr/bin/env python3
"""check.py PROGRAM: does macOS take this program? Both processors are in it, it asks only for
parts of the system, and its signature fits its bytes. The signature names nobody ("ad hoc"), but an
Apple processor refuses a program without one, and a change after the linker breaks it."""
import hashlib, struct, sys

NAMES = {0x01000007: "x86_64", 0x0100000C: "arm64"}
data = open(sys.argv[1], "rb").read()


def signed(code, at):
    """The kind of the signature that starts at `at`; it fails when a page has another hash."""
    magic, _, count = struct.unpack_from(">3I", code, at)
    assert magic == 0xFADE0CC0, "no signature"
    for n in range(count):
        slot, offset = struct.unpack_from(">2I", code, at + 12 + 8 * n)
        if slot != 0:
            continue
        book = at + offset
        flags, hashes = struct.unpack_from(">2I", code, book + 12)
        pages, limit = struct.unpack_from(">2I", code, book + 28)
        size, kind, _, shift = struct.unpack_from("4B", code, book + 36)
        assert kind == 2 and limit == at, "another kind of signature"
        for page in range(pages):
            bytes_ = code[page << shift : min((page + 1) << shift, limit)]
            kept = book + hashes + page * size
            assert hashlib.sha256(bytes_).digest() == code[kept : kept + size], f"page {page} changed after signing"
        assert flags & 2, "not an ad hoc signature"
        return f"ad hoc signature, {pages} pages checked"
    raise AssertionError("no list of pages")


magic, count = struct.unpack_from(">2I", data)
assert magic == 0xCAFEBABE, "not a program for more processors"
found = set()
for n in range(count):
    cpu, _, start, length, _ = struct.unpack_from(">5I", data, 8 + 20 * n)
    code, name = data[start : start + length], NAMES[cpu]
    at, asks, signature, lowest = 32, [], None, None
    for _ in range(struct.unpack_from("<I", code, 16)[0]):
        command, size = struct.unpack_from("<2I", code, at)
        if command == 0x0C:  # LC_LOAD_DYLIB
            text = struct.unpack_from("<I", code, at + 8)[0]
            asks.append(code[at + text : at + size].split(b"\0")[0].decode())
        elif command == 0x1D:  # LC_CODE_SIGNATURE
            signature = signed(code, struct.unpack_from("<I", code, at + 8)[0])
        elif command in (0x32, 0x24):  # LC_BUILD_VERSION, LC_VERSION_MIN_MACOSX
            raw = struct.unpack_from("<I", code, at + (12 if command == 0x32 else 8))[0]
            lowest = f"{raw >> 16}.{raw >> 8 & 255}"
        at += size
    print(f"{name}: macOS {lowest} or later; {signature or 'no signature'}; asks for {', '.join(asks)}")
    assert all(a.startswith(("/usr/lib/", "/System/Library/")) for a in asks), "not a part of macOS"
    assert signature or name == "x86_64", "an Apple processor refuses it"
    assert lowest, "no lowest version"
    found.add(name)
assert found == set(NAMES.values()), f"only {found}"
