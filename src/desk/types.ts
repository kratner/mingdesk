// The desk as the Rust core sends it (src-tauri/src/desk.rs, platform/mod.rs). Field names are the camelCase
// serde gives them; keep the two in step.

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface WindowInfo {
  id: number;
  pid: number;
  app: string;
  appId: string | null;
  /** Empty when macOS won't say. */
  title: string;
  frame: Rect;
  minimized: boolean;
  fullScreen: boolean;
  /** False for a window on another Mission Control desktop. */
  onCurrentDesktop: boolean;
  desktop: number | null;
  focused: boolean;
  /** Stacking order, 0 = front-most. */
  order: number;
}

/** A Mission Control desktop or a window's full-screen space. */
export interface Desktop {
  id: number;
  display: string;
  index: number;
  fullScreen: boolean;
  current: boolean;
}

export interface DeskDisplay {
  id: string;
  name: string;
  frame: Rect;
  main: boolean;
  /** False for a ghost: part of the current setup, not connected now. */
  connected: boolean;
  windows: WindowInfo[];
  desktops: Desktop[];
  /** Windows on the desktop showing now that the ones in front cover almost entirely. */
  covered: number[];
}

export interface SetupSummary {
  id: string;
  name: string;
  displayNames: string[];
}

export interface Desk {
  displays: DeskDisplay[];
  offscreen: WindowInfo[];
  bounds: Rect;
  setup: SetupSummary | null;
  otherSetups: SetupSummary[];
}

export type Action =
  | { kind: 'focus'; window: number }
  | { kind: 'minimize'; window: number }
  | { kind: 'close'; window: number }
  | { kind: 'bringAppForward'; pid: number };

/** A saved desk in the list (src-tauri/src/service.rs). */
export interface SnapshotSummary {
  id: number;
  name: string | null;
  automatic: boolean;
  /** This sign-in's automatic one, still being brought up to date. */
  current: boolean;
  /** Milliseconds since 1970. */
  taken: number;
  windows: number;
  apps: string[];
}

export interface RestoreProgress {
  snapshot: number;
  total: number;
  placed: number;
  done: boolean;
  missing: { app: string; title: string; why: string }[];
  /** Apps asked to close because the snapshot doesn't have them. */
  closing: string[];
}

export interface Snapshots {
  supported: boolean;
  snapshots: SnapshotSummary[];
  /** The desk from before the last restart, until it's restored or dismissed. */
  offer: number | null;
  restore: RestoreProgress | null;
}
