#!/usr/bin/env python3
"""hello-python: a minimal Orpheus process plugin (JSON-RPC 2.0 over stdio).

Every message is framed as ``Content-Length: <bytes>\\r\\n\\r\\n<json>`` (Appendix B.2).
stdout is reserved for the protocol; use the ``log`` method (or stderr) for diagnostics.
Only the Python standard library is used.
"""

import json
import sys

STDIN = sys.stdin.buffer
STDOUT = sys.stdout.buffer
MAX_FRAME = 4 * 1024 * 1024


def read_message():
    """Reads one framed message; returns None at end of stream."""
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
        name, _, value = line.partition(b":")
        if name.strip().lower() == b"content-length":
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
    STDOUT.write(b"Content-Length: %d\r\n\r\n" % len(body))
    STDOUT.write(body)
    STDOUT.flush()


def notify(method, params):
    send({"method": method, "params": params})


def log(level, text):
    notify("log", {"level": level, "message": text})


def handle_request(msg):
    method = msg.get("method")
    params = msg.get("params") or {}
    if method == "initialize":
        log("info", "hello-python started, granted=%s" % params.get("granted"))
        # `registered` activates contributions declared in plugin.toml [contributes].
        return {"plugin_version": "0.1.0", "registered": ["pydemo.say"]}
    if method == "$/ping":
        return {}
    if method == "cue.start":
        text = (params.get("params") or {}).get("text", "Hello from Python!")
        log("info", text)
        # Finished immediately; long cues return "running" and send cue.finished later.
        return {"state": "finished"}
    if method in ("cue.stop", "cue.pause", "cue.resume", "cue.arm", "shutdown"):
        return {}
    raise KeyError(method)


def main():
    while True:
        msg = read_message()
        if msg is None:
            return
        if "method" not in msg:
            continue  # a response or garbage: this plugin sends no requests
        if "id" not in msg:
            continue  # notification (event, settings.changed, …)
        try:
            send({"id": msg["id"], "result": handle_request(msg)})
        except KeyError as err:
            send({"id": msg["id"], "error": {"code": -32601, "message": "unknown method %s" % err}})
        if msg.get("method") == "shutdown":
            return


if __name__ == "__main__":
    main()
