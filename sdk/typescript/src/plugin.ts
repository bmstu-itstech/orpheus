/** Base class for Orpheus TypeScript/Node.js plugins (PLG-24). */

import { FrameParser, encodeMessage } from "./framing.js";
import { CueHandler, CueState, InitializeParams, InitializeResult, LogLevel } from "./types.js";

export class Plugin {
  public pluginVersion: string;
  public grantedCapabilities: string[] = [];
  public settings: Record<string, unknown> = {};

  private parser = new FrameParser();
  private cueHandlers = new Map<string, CueHandler>();
  private registeredKinds: string[] = [];
  private running = false;

  constructor(pluginVersion = "0.1.0") {
    this.pluginVersion = pluginVersion;
  }

  public registerCue(kind: string, handler: CueHandler): void {
    this.cueHandlers.set(kind, handler);
    if (!this.registeredKinds.includes(kind)) {
      this.registeredKinds.push(kind);
    }
  }

  public log(level: LogLevel, message: string): void {
    this.notify("log", { level, message });
  }

  public notify(method: string, params: Record<string, unknown> = {}): void {
    const msg = { jsonrpc: "2.0", method, params };
    process.stdout.write(encodeMessage(msg));
  }

  public cueFinished(cueId: string): void {
    this.notify("cue.finished", { cue_id: cueId });
  }

  public cueFailed(cueId: string, error: string): void {
    this.notify("cue.failed", { cue_id: cueId, reason: error });
  }

  public cueProgress(cueId: string, progress: number, message?: string): void {
    const params: Record<string, unknown> = {
      cue_id: cueId,
      progress: Math.max(0.0, Math.min(1.0, progress)),
    };
    if (message) {
      params.message = message;
    }
    this.notify("cue.progress", params);
  }

  private sendResponse(id: string | number, result: unknown): void {
    process.stdout.write(encodeMessage({ jsonrpc: "2.0", id, result }));
  }

  private sendError(id: string | number, code: number, message: string): void {
    process.stdout.write(encodeMessage({ jsonrpc: "2.0", id, error: { code, message } }));
  }

  private async handleRequest(method: string, params: Record<string, unknown>): Promise<unknown> {
    if (method === "initialize") {
      const init = params as unknown as InitializeParams;
      this.grantedCapabilities = init.granted || [];
      this.settings = init.settings || {};
      const res: InitializeResult = {
        plugin_version: this.pluginVersion,
        registered: this.registeredKinds,
      };
      return res;
    }

    if (method === "$/ping") {
      return {};
    }

    if (method === "cue.start") {
      const kind = String(params.kind || "");
      const cueId = String(params.cue_id || "");
      const cueParams = (params.params as Record<string, unknown>) || {};
      const handler = this.cueHandlers.get(kind);
      if (handler) {
        const out = await handler(cueId, cueParams);
        if (typeof out === "string") {
          return { state: out };
        }
        return out;
      }
      return { state: "failed", reason: `Unregistered cue kind: ${kind}` };
    }

    if (method === "cue.stop" || method === "cue.pause" || method === "cue.resume" || method === "cue.arm") {
      return {};
    }

    if (method === "shutdown") {
      this.running = false;
      return {};
    }

    throw new Error(`METHOD_NOT_FOUND: ${method}`);
  }

  public run(): void {
    this.running = true;

    process.stdin.on("data", async (chunk: Buffer) => {
      this.parser.append(chunk);

      while (this.running) {
        const raw = this.parser.nextMessage();
        if (raw === null) {
          break;
        }

        const msg = raw as Record<string, unknown>;
        if (typeof msg !== "object" || !msg || typeof msg.method !== "string") {
          continue;
        }

        const method = msg.method;
        const msgId = msg.id as string | number | undefined;
        const params = (msg.params as Record<string, unknown>) || {};

        if (msgId === undefined) {
          // Notification
          if (method === "shutdown") {
            this.running = false;
            process.exit(0);
          }
          continue;
        }

        try {
          const res = await this.handleRequest(method, params);
          this.sendResponse(msgId, res);
        } catch (e: unknown) {
          const err = e as Error;
          if (err.message && err.message.startsWith("METHOD_NOT_FOUND")) {
            this.sendError(msgId, -32601, err.message);
          } else {
            this.sendError(msgId, -32603, err.message || "Internal error");
          }
        }
      }
    });

    process.stdin.on("end", () => {
      this.running = false;
    });
  }
}
