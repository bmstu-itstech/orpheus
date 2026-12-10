"""Plugin lifecycle and dispatcher implementation for Orpheus (PLG-24)."""

import sys
from typing import Any, Callable, Dict, List, Optional, Union

from .framing import FrameReader, write_message
from .models import CueState, LogLevel


class Plugin:
    """Base class for an Orpheus process plugin.

    Handles stdio JSON-RPC 2.0 protocol, heartbeat ($/ping), initialize handshake,
    cue dispatching, log forwarding, and clean shutdown.
    """

    def __init__(self, plugin_version: str = "0.1.0"):
        self.plugin_version = plugin_version
        self.reader = FrameReader()
        self.running = False
        self.granted_capabilities: List[str] = []
        self.settings: Dict[str, Any] = {}
        self._cue_handlers: Dict[str, Callable[[str, Dict[str, Any]], Union[CueState, str, Dict[str, Any]]]] = {}
        self._registered_kinds: List[str] = []
        self._next_id = 1

    def register_cue(
        self,
        kind: str,
        handler: Callable[[str, Dict[str, Any]], Union[CueState, str, Dict[str, Any]]],
    ) -> None:
        """Registers a cue handler callback for a cue kind declared in plugin.toml."""
        self._cue_handlers[kind] = handler
        if kind not in self._registered_kinds:
            self._registered_kinds.append(kind)

    def log(self, level: Union[LogLevel, str], message: str) -> None:
        """Sends a log notification to the host."""
        lvl = level.value if isinstance(level, LogLevel) else str(level)
        self.notify("log", {"level": lvl, "message": message})

    def notify(self, method: str, params: Optional[Dict[str, Any]] = None) -> None:
        """Sends a JSON-RPC notification to the host."""
        write_message({
            "jsonrpc": "2.0",
            "method": method,
            "params": params or {},
        })

    def send_command(self, payload: Dict[str, Any]) -> None:
        """Sends a command to the core bus (requires project.write or runtime.control capability)."""
        self.notify("command.send", payload)

    def cue_finished(self, cue_id: str) -> None:
        """Notifies the host that an asynchronous running cue has finished."""
        self.notify("cue.finished", {"cue_id": cue_id})

    def cue_failed(self, cue_id: str, error: str) -> None:
        """Notifies the host that a cue execution failed."""
        self.notify("cue.failed", {"cue_id": cue_id, "reason": error})

    def cue_progress(self, cue_id: str, progress: float, message: Optional[str] = None) -> None:
        """Reports execution progress (0.0 to 1.0) for a running cue."""
        params: Dict[str, Any] = {"cue_id": cue_id, "progress": max(0.0, min(1.0, progress))}
        if message:
            params["message"] = message
        self.notify("cue.progress", params)

    def on_init(self, granted: List[str], settings: Dict[str, Any]) -> None:
        """Hook called when the host initializes the plugin."""
        pass

    def on_shutdown(self) -> None:
        """Hook called when the host shuts down the plugin."""
        pass

    def on_cue_stop(self, cue_id: str) -> None:
        """Hook called when a cue is requested to stop."""
        pass

    def _handle_request(self, method: str, params: Dict[str, Any]) -> Any:
        if method == "initialize":
            self.granted_capabilities = params.get("granted") or []
            self.settings = params.get("settings") or {}
            self.on_init(self.granted_capabilities, self.settings)
            return {
                "plugin_version": self.plugin_version,
                "registered": self._registered_kinds,
            }

        if method == "$/ping":
            return {}

        if method == "cue.start":
            cue_id = params.get("cue_id", "")
            kind = params.get("kind", "")
            cue_params = params.get("params") or {}
            handler = self._cue_handlers.get(kind)
            if handler:
                result = handler(cue_id, cue_params)
                if isinstance(result, dict):
                    return result
                if isinstance(result, (CueState, str)):
                    val = result.value if isinstance(result, CueState) else result
                    return {"state": val}
                return {"state": "finished"}
            return {"state": "failed", "reason": f"Unregistered cue kind: {kind}"}

        if method == "cue.stop":
            cue_id = params.get("cue_id", "")
            self.on_cue_stop(cue_id)
            return {}

        if method in ("cue.pause", "cue.resume", "cue.arm"):
            return {}

        if method == "shutdown":
            self.on_shutdown()
            self.running = False
            return {}

        raise KeyError(method)

    def run(self) -> None:
        """Runs the main plugin dispatch loop on stdio."""
        self.running = True
        while self.running:
            msg = self.reader.read_message()
            if msg is None:
                break
            if not isinstance(msg, dict):
                continue
            if "method" not in msg:
                continue

            msg_id = msg.get("id")
            method = msg["method"]
            params = msg.get("params") or {}

            if msg_id is None:
                # Notification
                if method == "shutdown":
                    self.on_shutdown()
                    break
                continue

            # Request
            try:
                res = self._handle_request(method, params)
                write_message({
                    "jsonrpc": "2.0",
                    "id": msg_id,
                    "result": res,
                })
            except KeyError:
                write_message({
                    "jsonrpc": "2.0",
                    "id": msg_id,
                    "error": {
                        "code": -32601,
                        "message": f"Method not found: {method}",
                    },
                })
            except Exception as e:
                write_message({
                    "jsonrpc": "2.0",
                    "id": msg_id,
                    "error": {
                        "code": -32603,
                        "message": str(e),
                    },
                })
