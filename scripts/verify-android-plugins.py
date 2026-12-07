#!/usr/bin/env python3
"""Inspect the packaged catalog and native factory IDs without launching the application."""
import json
from pathlib import Path
import struct
import sys
import zipfile


def factory_symbols(native):
    """Read defined ELF64 symbols: catalog strings alone do not prove that a factory was linked."""
    if native[:6] != b"\x7fELF\x02\x01":
        raise SystemExit("Expected a little endian ELF64 native library")
    section_offset = struct.unpack_from("<Q", native, 40)[0]
    section_size, section_count = struct.unpack_from("<HH", native, 58)
    sections = [struct.unpack_from("<IIQQQQIIQQ", native, section_offset + i * section_size)
                for i in range(section_count)]
    names = []
    for section in sections:
        if section[1] != 2:  # SHT_SYMTAB; the android profile keeps symbols, strips debug data only.
            continue
        strings = sections[section[6]]
        table = native[strings[4]:strings[4] + strings[5]]
        for at in range(section[4], section[4] + section[5], section[9]):
            name, info, _, index, _, _ = struct.unpack_from("<IBBHQQ", native, at)
            if index and info & 15 == 2:  # defined STT_FUNC
                end = table.find(b"\0", name)
                names.append(table[name:end])
    return names


apk = Path(sys.argv[1])
abi = sys.argv[2]
expected = json.loads(Path("vendor/android-plugins/catalog.json").read_text())
with zipfile.ZipFile(apk) as package:
    actual = json.loads(package.read("assets/vendor/plugins/catalog.json"))
    if actual != expected:
        raise SystemExit("APK contains an outdated or incomplete vendor catalog")
    native = package.read(f"lib/{abi}/{actual['native_library']}")
    if native[:4] != b"\x7fELF":
        raise SystemExit("APK is missing the native plugin implementation")
    missing = [p["id"] for p in actual["plugins"] if p["id"].encode() not in native]
    if missing:
        raise SystemExit("Native APK is missing bundled plugin IDs: " + ", ".join(missing))
    symbols = factory_symbols(native)
    missing = [p["crate"] for p in actual["plugins"]
               if not any((p["crate"].replace("-", "_") + "11linked_clap11get_factory").encode() in s
                          for s in symbols)]
    if missing:
        raise SystemExit("Native APK is missing linked plugin factories: " + ", ".join(missing))
instruments = sum(p["kind"] == "instrument" for p in actual["plugins"])
effects = sum(p["kind"] == "effect" for p in actual["plugins"])
print(f"APK vendor pack: {instruments} instruments + {effects} effects; catalog, IDs and all linked factories present ({abi}).")
