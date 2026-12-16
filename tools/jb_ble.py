#!/usr/bin/env python3
"""Bluetooth LE tool for jailbrewed devices (GATT service: see pill/src/ble.rs).

Usage:
  jb_ble.py scan [seconds]                 list devices and their broadcast values
  jb_ble.py [--name N | --address A] status
  jb_ble.py [--name N | --address A] settings
  jb_ble.py [--name N | --address A] set key=value [key=value ...]
  jb_ble.py [--name N | --address A] sleep | stay | reboot | erase_stock_secrets
  jb_ble.py [--name N | --address A] watch [seconds]   status notifications
  jb_ble.py [--name N | --address A] ota <image.bin>    firmware update (needs USB power)

A sleeping Pill wakes every `sleep_s` seconds (or on motion) for a few seconds. The tool
waits up to --wait seconds (default 60) for it. A connection keeps the Pill awake; `sleep`
lets it sleep again. Values of `set` are JSON if they parse as JSON, else text. A settings
write needs USB power on the Pill (ADR 0003).

Needs bleak (nix-shell -p 'python3.withPackages (ps: [ps.bleak])').
"""
import argparse
import asyncio
import json
import struct
import sys
import time
import zlib

from bleak import BleakClient, BleakScanner
from bleak.exc import BleakError

BASE = "6a627277-{:04x}-4f6c-b5a1-2d6b3c9e0f11"
STATUS, SETTINGS, COMMAND = BASE.format(0x0101), BASE.format(0x0102), BASE.format(0x0103)
OTA_CTRL, OTA_DATA = BASE.format(0x0201), BASE.format(0x0202)
RAPT_COMPANY = 0x4152
ATT_ERRORS = {0x80: "USB power required (ADR 0003)", 0x81: "invalid value"}


def decode_rapt(md):
    """RAPT v2 metrics (see pill/src/rapt.rs)."""
    if len(md) != 23 or md[:2] != b"PT" or md[2] != 2:
        return None
    _, _, vel_ok, vel, temp, grav, x, y, z, batt = struct.unpack(">BBBfHfhhhh", md[2:])
    return {
        "temp_c": round(temp / 128 - 273.15, 2),
        "sg": round(grav / 1000, 4) if grav else None,
        "xyz_mg": [x / 16, y / 16, z / 16],
        "battery_pct": round(batt / 256),
    }


async def scan(seconds):
    seen = {}

    def cb(dev, adv):
        md = adv.manufacturer_data.get(RAPT_COMPANY)
        if md is not None:
            seen[dev.address] = (adv.local_name, adv.rssi, decode_rapt(md))

    async with BleakScanner(cb):
        await asyncio.sleep(seconds)
    for addr, (name, rssi, vals) in seen.items():
        print(f"{addr}  {name!r:20}  rssi {rssi}  {vals}")
    if not seen:
        print("no RAPT broadcasts found")


async def find(args):
    def match(dev, adv):
        if args.address:
            return dev.address.lower() == args.address.lower()
        return (adv.local_name or dev.name) == args.name

    print(f"waiting up to {args.wait} s for the device ...", file=sys.stderr)
    dev = await BleakScanner.find_device_by_filter(match, timeout=args.wait)
    if dev is None:
        sys.exit("device not found")
    return dev


def att_error(e):
    text = str(e)
    for code, meaning in ATT_ERRORS.items():
        if f"0x{code:02x}" in text.lower() or f"0x{code:02X}" in text:
            return f"{meaning} ({text})"
    return text


async def connect(args):
    """Connects; if the wake window ends first, waits for the next wake (3 tries)."""
    for attempt in range(3):
        dev = await find(args)
        c = BleakClient(dev)
        try:
            await c.connect()
            return c
        except (BleakError, TimeoutError) as e:
            print(f"connect failed ({e or type(e).__name__}), waiting for the next wake", file=sys.stderr)
    sys.exit("could not connect")


async def run(args):
    c = await connect(args)
    try:
        await command(c, args)
    finally:
        await c.disconnect()


async def command(c, args):
    if args.cmd == "status":
        print(json.dumps(json.loads(await c.read_gatt_char(STATUS)), indent=2))
    elif args.cmd == "settings":
        print(json.dumps(json.loads(await c.read_gatt_char(SETTINGS)), indent=2))
    elif args.cmd == "set":
        patch = {}
        for kv in args.values:
            k, _, v = kv.partition("=")
            try:
                patch[k] = json.loads(v)
            except json.JSONDecodeError:
                patch[k] = v
        try:
            await c.write_gatt_char(SETTINGS, json.dumps(patch).encode(), response=True)
        except BleakError as e:
            sys.exit(f"refused: {att_error(e)}")
        print(json.dumps(json.loads(await c.read_gatt_char(SETTINGS)), indent=2))
    elif args.cmd in ("sleep", "stay", "reboot", "erase_stock_secrets"):
        try:
            await c.write_gatt_char(COMMAND, args.cmd.encode(), response=True)
        except BleakError as e:
            if args.cmd != "reboot":  # a reboot drops the link before the response
                sys.exit(f"refused: {att_error(e)}")
        print("ok")
    elif args.cmd == "ota":
        await ota(c, args)
    elif args.cmd == "watch":
        await c.start_notify(STATUS, lambda _, data: print(data.decode()))
        await asyncio.sleep(args.seconds)


async def ota(c, args):
    image = open(args.image, "rb").read()
    if image[:1] != b"\xe9":
        sys.exit(f"{args.image} is not an ESP app image (no 0xE9 magic byte)")
    crc = zlib.crc32(image)
    print(f"image {args.image}: {len(image)} bytes, crc32 {crc:08x}")
    old = json.loads(await c.read_gatt_char(STATUS)).get("build")
    print(f"running: {old}")

    replies = asyncio.Queue()
    await c.start_notify(OTA_CTRL, lambda _, d: replies.put_nowait(d.decode()))

    async def reply(timeout):
        r = await asyncio.wait_for(replies.get(), timeout)
        if r.startswith("ERR"):
            sys.exit(f"device: {r}")
        return r

    try:
        await c.write_gatt_char(OTA_CTRL, f"begin {len(image)} {crc:08x}".encode(), response=True)
    except BleakError as e:
        sys.exit(f"refused: {att_error(e)}")
    print("erasing the other slot ...")
    r = await reply(60)
    if not r.startswith("READY"):
        sys.exit(f"unexpected answer: {r}")
    block = int(r.split()[1])
    # BlueZ reports the default MTU (23) until it is asked for the negotiated one.
    acquire = getattr(c._backend, "_acquire_mtu", None)
    if acquire is not None:
        await acquire()
    packet = c.mtu_size - 3 - 4  # ATT header, offset
    print(f"MTU {c.mtu_size}, {packet} bytes per packet, {block} bytes per block")

    offset, retries, t0 = 0, 0, time.time()
    while offset < len(image):
        end = min(offset + block, len(image))
        for p in range(offset, end, packet):
            chunk = image[p:min(p + packet, end)]
            await c.write_gatt_char(OTA_DATA, struct.pack("<I", p) + chunk, response=False)
        r = await reply(10)
        word, value = r.split()[0], int(r.split()[1])
        if word == "RETRY":
            retries += 1
            if retries > 20:
                sys.exit("too many retries")
            await asyncio.sleep(0.2)
            # Drop answers to packets that were already in flight.
            while not replies.empty():
                replies.get_nowait()
        offset = value
        rate = offset / 1024 / max(time.time() - t0, 0.001)
        print(f"\r  {offset}/{len(image)} bytes ({100 * offset // len(image)}%), {rate:.1f} KB/s, retries {retries}", end="", flush=True)
    print()
    await c.write_gatt_char(OTA_CTRL, b"end", response=True)
    r = await reply(30)
    if r != "DONE":
        sys.exit(f"unexpected answer: {r}")
    print(f"device: DONE in {time.time() - t0:.1f} s, it restarts now")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--name", default="jailbrewed Pill")
    ap.add_argument("--address")
    ap.add_argument("--wait", type=float, default=60)
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("scan")
    p.add_argument("seconds", nargs="?", type=float, default=10)
    for name in ("status", "settings", "sleep", "stay", "reboot", "erase_stock_secrets"):
        sub.add_parser(name)
    p = sub.add_parser("set")
    p.add_argument("values", nargs="+")
    p = sub.add_parser("ota")
    p.add_argument("image")
    p = sub.add_parser("watch")
    p.add_argument("seconds", nargs="?", type=float, default=30)
    args = ap.parse_args()
    asyncio.run(scan(args.seconds) if args.cmd == "scan" else run(args))


if __name__ == "__main__":
    main()
