#!/usr/bin/env python3
"""OSC Bridge example plugin for Orpheus (PLG-24).

Demonstrates sending OSC packets over UDP from a process plugin using standard Python libraries.
"""

import json
import socket
import struct
import sys

STDIN = sys.stdin.buffer
STDOUT = sys.stdout.buffer
MAX_FRAME = 4 * 1024 * 1024


def read_message():
    length = None
    while True:
        line = STDIN.readline(1024)
        if not line:
            return None
        line = line.strip()
        if not line:
            if length is None:
                continue
            break
        name, sep, value = line.partition(b":")
        if sep and name.strip().lower() == b"content-length":
            length = int(value.strip())
    if length > MAX_FRAME:
        STDIN.read(length)
        return {}
    body = STDIN.read(length)
    try:
        return json.loads(body.decode("utf-8"))
    except ValueError:
        return {}


def send(message):
    message["jsonrpc"] = "2.0"
    body = json.dumps(message, ensure_ascii=False).encode("utf-8")
    STDOUT.write(f"Content-Length: {len(body)}\r\n\r\n".encode("ascii"))
    STDOUT.write(body)
    STDOUT.flush()


def notify(method, params):
    send({"method": method, "params": params})


def log(level, text):
    notify("log", {"level": level, "message": text})


def pad4(data: bytes) -> bytes:
    pad = (4 - (len(data) % 4)) % 4
    return data + b"\x00" * pad


def encode_osc(address: str, val: str) -> bytes:
    """Builds a minimal OSC packet with string argument: address, type tag `,s`, and value."""
    addr_bytes = pad4(address.encode("ascii") + b"\x00")
    types_bytes = pad4(b",s\x00")
    val_bytes = pad4(val.encode("utf-8") + b"\x00")
    return addr_bytes + types_bytes + val_bytes


def handle_request(msg):
    method = msg.get("method")
    params = msg.get("params") or {}

    if method == "initialize":
        log("info", "osc-bridge initialized, granted=%s" % params.get("granted"))
        return {"plugin_version": "0.1.0", "registered": ["osc.send"]}

    if method == "$/ping":
        return {}

    if method == "cue.start":
        cue_params = params.get("params") or {}
        host = cue_params.get("host", "127.0.0.1")
        port = int(cue_params.get("port", 8000))
        address = cue_params.get("address", "/orpheus")
        val = str(cue_params.get("value", "go"))

        try:
            packet = encode_osc(address, val)
            sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            sock.sendto(packet, (host, port))
            sock.close()
            log("info", f"OSC sent to {host}:{port} -> {address} '{val}'")
        except Exception as e:
            log("warn", f"OSC send error: {e}")

        return {"state": "finished"}

    if method in ("cue.stop", "cue.pause", "cue.resume", "cue.arm", "shutdown"):
        return {}

    raise KeyError(method)


def main():
    while True:
        msg = read_message()
        if msg is None:
            return
        if "method" not in msg or "id" not in msg:
            continue
        try:
            send({"id": msg["id"], "result": handle_request(msg)})
        except KeyError as err:
            send({"id": msg["id"], "error": {"code": -32601, "message": f"unknown method {err}"}})
        if msg.get("method") == "shutdown":
            return


if __name__ == "__main__":
    main()
