# @orpheus/plugin

TypeScript / JavaScript SDK for Orpheus process plugins (§15, PLG-24).

## Usage

```typescript
import { Plugin } from "@orpheus/plugin";

const plugin = new Plugin("0.1.0");

plugin.registerCue("tsdemo.say", async (cueId, params) => {
  const text = (params.text as string) || "Hello from TypeScript!";
  plugin.log("info", `Executing cue ${cueId}: ${text}`);
  return "finished";
});

plugin.run();
```
