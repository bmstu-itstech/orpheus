# hello-python

A minimal Orpheus **process** plugin written in Python 3 (standard library only). It speaks
JSON-RPC 2.0 over stdin/stdout with `Content-Length` framing and registers the `pydemo.say`
cue kind, which writes the cue's `text` parameter to the plugin log.

Requires `python3` in `PATH` (`python` on Windows).

> **Warning (PLG-03):** process plugins are not OS-sandboxed in v1 and run with your user
> account's permissions. Install only plugins you trust.
