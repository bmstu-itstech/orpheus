/** Type definitions for the Orpheus plugin contract. */

export type CueState = "finished" | "running" | "failed";

export type LogLevel = "debug" | "info" | "warn" | "error";

export interface InitializeParams {
  api_version: string;
  granted: string[];
  settings: Record<string, unknown>;
}

export interface InitializeResult {
  plugin_version: string;
  registered: string[];
}

export interface CueStartParams {
  cue_id: string;
  kind: string;
  params: Record<string, unknown>;
  at_us?: number;
}

export interface CueStartResult {
  state: CueState;
}

export type CueHandler = (
  cueId: string,
  params: Record<string, unknown>
) => Promise<CueState | CueStartResult> | CueState | CueStartResult;
