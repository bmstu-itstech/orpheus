# OSC Bridge Example Plugin

A process plugin for Orpheus that sends Open Sound Control (OSC) messages over UDP (§15, PLG-24).

## Capabilities
- Requires `net.udp` capability to send UDP datagrams.

## Contributes
- `osc.send`: cue that sends an OSC packet to a target host and port.
  - `host`: destination host (default: `127.0.0.1`)
  - `port`: destination port (default: `8000`)
  - `address`: OSC pattern (e.g. `/show/go` or `/light/preset`)
  - `value`: text payload
