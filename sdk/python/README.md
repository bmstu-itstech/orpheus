# Orpheus Plugin SDK for Python

Python SDK for authoring process plugins for Orpheus (§15, PLG-24).

## Features
- Complete implementation of JSON-RPC 2.0 with `Content-Length` framing over stdio
- Declarative cue registration
- Handshake (`initialize`), heartbeat (`$/ping`), and graceful `shutdown`
- Logging, command execution, and cue lifecycle (`finished`, `failed`, `progress`)

## Quickstart

```python
from orpheus_plugin import Plugin, CueState

plugin = Plugin(plugin_version="0.1.0")

def handle_say(cue_id, params):
    text = params.get("text", "Hello World")
    plugin.log("info", f"Executing cue {cue_id}: {text}")
    return CueState.FINISHED

plugin.register_cue("demo.say", handle_say)

if __name__ == "__main__":
    plugin.run()
```
