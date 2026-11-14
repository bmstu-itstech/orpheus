"""Content-Length framing for stdio JSON-RPC transport (Appendix B.2, PLG-21)."""

import json
import sys
from typing import Any, BinaryIO, Dict, Optional

MAX_FRAME_SIZE = 4 * 1024 * 1024  # 4 MB limit


class FrameReader:
    """Reads Content-Length framed JSON messages from a binary input stream."""

    def __init__(self, stream: Optional[BinaryIO] = None, max_frame_size: int = MAX_FRAME_SIZE):
        self.stream = stream or sys.stdin.buffer
        self.max_frame_size = max_frame_size

    def read_message(self) -> Optional[Dict[str, Any]]:
        """Reads one framed JSON object; returns None on EOF."""
        length = None
        while True:
            line = self.stream.readline(1024)
            if not line:
                return None
            line = line.strip()
            if not line:
                if length is None:
                    continue
                break
            name, sep, value = line.partition(b":")
            if sep and name.strip().lower() == b"content-length":
                try:
                    length = int(value.strip())
                except ValueError:
                    length = 0

        if length is None or length <= 0:
            return {}

        if length > self.max_frame_size:
            self.stream.read(length)
            return {}

        body = self.stream.read(length)
        if len(body) < length:
            return None

        try:
            return json.loads(body.decode("utf-8"))
        except (ValueError, UnicodeDecodeError):
            return {}


def write_message(message: Dict[str, Any], stream: Optional[BinaryIO] = None) -> None:
    """Writes a Content-Length framed JSON message to a binary output stream."""
    out = stream or sys.stdout.buffer
    body = json.dumps(message, ensure_ascii=False).encode("utf-8")
    header = f"Content-Length: {len(body)}\r\n\r\n".encode("ascii")
    out.write(header)
    out.write(body)
    out.flush()
