#!/usr/bin/env python3
"""Host side of the serial update over UART0 (protocol: crates/serial-ota/src/lib.rs).

Works with every jailbrewed app that runs the serial-ota crate.

Usage:
  serial_ota.py [--port /dev/ttyUSB0] ping
  serial_ota.py [--port /dev/ttyUSB0] ping --wait 60   (keeps a sleeping Pill awake)
  serial_ota.py [--port /dev/ttyUSB0] sleep             (lets it sleep again)
  serial_ota.py [--port /dev/ttyUSB0] reboot
  serial_ota.py [--port /dev/ttyUSB0] flash pill/target/firmware.bin
  serial_ota.py [--port /dev/ttyUSB0] monitor [seconds]
  serial_ota.py [--port /dev/ttyUSB0] settings
  serial_ota.py [--port /dev/ttyUSB0] set [key=value ...] [--file tools/config.yml]

The port is opened with DTR and RTS off, so the adapter does not touch EN or IO0.
Needs pyserial (nix-shell -p python3Packages.pyserial).
"""
import argparse
import json
import struct
import sys
import time
import zlib

import serial

import jb_config

CHUNK = 4096


def open_port(name):
    s = serial.Serial()
    s.port = name
    s.baudrate = 115200
    s.timeout = 0.2
    s.dtr = False
    s.rts = False
    s.open()
    return s


def wait_reply(s, prefixes, timeout, echo=False):
    """Read lines until one starts with a prefix in `prefixes`. Other lines are log lines."""
    end = time.time() + timeout
    while time.time() < end:
        raw = s.readline()
        if not raw:
            continue
        line = raw.decode(errors="replace").rstrip("\r\n")
        if any(line.startswith(p) for p in prefixes):
            return line
        if echo:
            print(f"  | {line}")
    return None


def ping(s, wait=0.0):
    """PING; with `wait`, repeat until the Pill wakes (it listens for 3 s after each wake).
    An answered PING keeps the Pill awake until `sleep`."""
    end = time.time() + wait
    while True:
        s.reset_input_buffer()
        s.write(b"PING\n")
        r = wait_reply(s, ["#PONG"], 0.4 if wait else 3)
        if r or time.time() >= end:
            break
    print(r or "no answer")
    return r


def flash(s, path):
    img = open(path, "rb").read()
    if img[0] != 0xE9:
        sys.exit(f"{path} is not an ESP app image (first byte 0x{img[0]:02x}, expected 0xe9)")
    crc = zlib.crc32(img)
    print(f"image {path}: {len(img)} bytes, crc32 {crc:08x}")
    if not ping(s, wait=60):
        sys.exit("the device does not answer PING")

    s.reset_input_buffer()
    s.write(f"OTA {len(img)} {crc:08x}\n".encode())
    print("erasing the other slot ...")
    r = wait_reply(s, ["#OTA READY", "#OTA ERR"], 60)
    if not r or not r.startswith("#OTA READY"):
        sys.exit(f"device: {r or 'no answer'}")
    max_chunk = int(r.split()[2])
    chunk_size = min(CHUNK, max_chunk)

    offset, retries, t0 = 0, 0, time.time()
    while offset < len(img):
        chunk = img[offset:offset + chunk_size]
        s.write(struct.pack("<I", len(chunk)) + chunk + struct.pack("<I", zlib.crc32(chunk)))
        r = wait_reply(s, ["#OTA OK", "#OTA RETRY", "#OTA ERR"], 15)
        if r is None:
            sys.exit(f"no answer at offset {offset}")
        word, arg = r.split()[1], r.split(maxsplit=2)[2]
        if word == "ERR":
            sys.exit(f"device: {r}")
        if word == "RETRY":
            retries += 1
            if retries > 20:
                sys.exit("too many retries")
            offset = int(arg)
            continue
        offset = int(arg)
        pct = 100 * offset // len(img)
        rate = offset / (time.time() - t0) / 1024
        print(f"\r  {offset}/{len(img)} bytes ({pct}%), {rate:.1f} KB/s, retries {retries}", end="", flush=True)
    print()

    r = wait_reply(s, ["#OTA DONE", "#OTA ERR"], 30)
    print(f"device: {r or 'no answer'}")
    if r != "#OTA DONE":
        sys.exit(1)

    print("waiting for the new app ...")
    time.sleep(3)
    if not ping(s, wait=30):
        sys.exit("the new app does not answer PING")


def monitor(s, seconds):
    """Print lines with the host time in seconds since the start of the monitor."""
    t0 = time.time()
    end = t0 + seconds
    while time.time() < end:
        raw = s.readline()
        if raw:
            print(f"{time.time() - t0:7.2f}  {raw.decode(errors='replace').rstrip(chr(13) + chr(10))}")


def settings_command(s, line, prefix):
    """Sends a settings command (the Pill is woken first) and prints the JSON answer."""
    if not ping(s, 60):
        sys.exit(1)
    s.write(line.encode() + b"\n")
    r = wait_reply(s, [prefix], 5)
    if not r:
        sys.exit("no answer")
    if r.startswith("#SET ERR "):
        sys.exit("refused: " + r[len("#SET ERR "):])
    for p in ("#SET OK ", "#SETTINGS "):
        if r.startswith(p):
            r = r[len(p):]
    print(json.dumps(json.loads(r), indent=2))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", default="/dev/ttyUSB0")
    sub = ap.add_subparsers(dest="cmd", required=True)
    pp = sub.add_parser("ping")
    pp.add_argument("--wait", type=float, default=0)
    sub.add_parser("sleep")
    sub.add_parser("reboot")
    f = sub.add_parser("flash")
    f.add_argument("image")
    m = sub.add_parser("monitor")
    m.add_argument("seconds", nargs="?", type=float, default=30)
    sub.add_parser("settings")
    st = sub.add_parser("set", help="key=value ... and/or --file config.yml")
    st.add_argument("values", nargs="*")
    st.add_argument("--file", "-f")
    a = ap.parse_args()
    if a.cmd == "set":
        patch = jb_config.patch(a.file, a.values)

    s = open_port(a.port)
    if a.cmd == "ping":
        sys.exit(0 if ping(s, a.wait) else 1)
    elif a.cmd == "sleep":
        s.write(b"SLEEP\n")
        print(wait_reply(s, ["#SLEEP"], 3) or "no answer")
    elif a.cmd == "reboot":
        s.write(b"REBOOT\n")
        print(wait_reply(s, ["#REBOOT"], 3) or "no answer")
    elif a.cmd == "flash":
        flash(s, a.image)
    elif a.cmd == "monitor":
        monitor(s, a.seconds)
    elif a.cmd == "settings":
        settings_command(s, "SETTINGS", "#SETTINGS ")
    elif a.cmd == "set":
        settings_command(s, "SET " + json.dumps(patch, separators=(",", ":")), "#SET ")


if __name__ == "__main__":
    main()
