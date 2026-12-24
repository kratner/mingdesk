// The board's line to the Rust core. Outside Tauri (a plain browser: npm run dev, screenshots) it works on the
// made-up desk in mock.ts instead, so the board can be developed and checked without touching real windows.

import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { mockDesk } from './mock';
import type { Action, Desk, Snapshots } from './types';

export const inTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

let mock: Desk | null = null;
const mockListeners = new Set<(d: Desk) => void>();
function mockState(): Desk {
  if (!mock) mock = mockDesk(new URLSearchParams(window.location.search).get('mock'));
  return mock;
}

/** A real desk saved by "Export desk": `?snapshot=<file>` loads snapshots/<file> (npm run dev serves the folder). */
async function loadSnapshot(): Promise<void> {
  const name = new URLSearchParams(window.location.search).get('snapshot');
  if (mock || !name) return;
  const res = await fetch(`/snapshots/${encodeURIComponent(name)}`);
  if (!res.ok) throw new Error(`No snapshots/${name} (${res.status}).`);
  const file = await res.json();
  mock = (file && file.desk ? file.desk : file) as Desk;
}

/** Saves the desk as it is now to a JSON file (Downloads, shown in Finder) and returns where. */
export async function exportDesk(): Promise<string> {
  const now = new Date();
  const two = (n: number) => String(n).padStart(2, '0');
  const stamp = `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}-${two(now.getHours())}${two(now.getMinutes())}${two(now.getSeconds())}`;
  if (inTauri) return invoke<string>('export_desk', { stamp });
  const file = { kind: 'mingdesk-snapshot', format: 1, exported: stamp, version: 'dev', platform: 'browser', desk: mockState() };
  const a = document.createElement('a');
  a.href = URL.createObjectURL(new Blob([JSON.stringify(file, null, 2)], { type: 'application/json' }));
  a.download = `MingDesk desk ${stamp}.json`;
  a.click();
  return a.download;
}
// structuredClone needs Safari 15.4; the mock desk is plain JSON anyway.
const copy = (d: Desk): Desk => JSON.parse(JSON.stringify(d));
function mockChanged() {
  const d = copy(mockState());
  mockListeners.forEach((f) => f(d));
}

export async function getDesk(): Promise<Desk> {
  if (inTauri) return invoke<Desk>('desk');
  await loadSnapshot();
  return copy(mockState());
}

/** Calls `onChange` with every new desk the core reports. Returns a function that stops listening. */
export async function watchDesk(onChange: (d: Desk) => void): Promise<() => void> {
  if (inTauri) return listen<Desk>('desk', (e) => onChange(e.payload));
  mockListeners.add(onChange);
  return () => mockListeners.delete(onChange);
}

export async function act(action: Action): Promise<void> {
  if (inTauri) return invoke('act', { action });
  const desk = mockState();
  const all = [...desk.displays.flatMap((d) => d.windows), ...desk.offscreen];
  if (action.kind === 'bringAppForward') return;
  const w = all.find((x) => x.id === action.window);
  if (!w) throw new Error('That window has closed.');
  if (action.kind === 'minimize') w.minimized = true;
  if (action.kind === 'focus') {
    all.forEach((x) => (x.focused = false));
    Object.assign(w, { minimized: false, focused: true, order: -1 });
  }
  if (action.kind === 'close') {
    desk.displays.forEach((d) => (d.windows = d.windows.filter((x) => x.id !== w.id)));
    desk.offscreen = desk.offscreen.filter((x) => x.id !== w.id);
  }
  mockChanged();
}

export async function adoptSetup(): Promise<void> {
  if (inTauri) return invoke('adopt_setup');
  const desk = mockState();
  desk.otherSetups.unshift(desk.setup!);
  desk.displays = desk.displays.filter((d) => d.connected);
  desk.setup = { id: 'adopted', name: desk.displays.map((d) => d.name).join(' + '), displayNames: desk.displays.map((d) => d.name) };
  mockChanged();
}

export async function renameSetup(id: string, name: string): Promise<void> {
  if (inTauri) return invoke('rename_setup', { id, name });
  const desk = mockState();
  [desk.setup, ...desk.otherSetups].forEach((s) => s && s.id === id && (s.name = name.trim() || s.name));
  mockChanged();
}

export async function forgetSetup(id: string): Promise<void> {
  if (inTauri) return invoke('forget_setup', { id });
  const desk = mockState();
  desk.otherSetups = desk.otherSetups.filter((s) => s.id !== id);
  mockChanged();
}

/** Apps' icons as data URLs, by app id; null once the core has said it has none (the badge keeps the initial). */
const icons = new Map<string, string | null>();
const asking = new Map<string, Promise<string | null>>();

/** The icon already known for an app, without asking: a URL, null for none, undefined if not asked yet. */
export function knownIcon(appId: string): string | null | undefined {
  return icons.get(appId);
}

/** Asks the core for an app's icon once; every badge for that app shares the answer. */
export function appIcon(appId: string): Promise<string | null> {
  if (icons.has(appId)) return Promise.resolve(icons.get(appId)!);
  if (!inTauri) return Promise.resolve(null);
  let p = asking.get(appId);
  if (!p) {
    p = invoke<string | null>('app_icon', { appId })
      .catch(() => null)
      .then((url) => {
        icons.set(appId, url);
        asking.delete(appId);
        return url;
      });
    asking.set(appId, p);
  }
  return p;
}

// Snapshots. In the browser preview, `?offer` shows the board as it is after a restart.
let mockSnaps: Snapshots | null = null;
const snapListeners = new Set<() => void>();
function mockSnapshots(): Snapshots {
  const offer = new URLSearchParams(window.location.search).has('offer');
  mockSnaps ??= {
    supported: true,
    snapshots: [
      { id: 2, name: null, automatic: true, current: !offer, taken: Date.now() - 3 * 60_000, windows: 9, apps: ['Safari', 'Notes', 'Mail', 'Finder', 'Terminal'] },
      { id: 1, name: 'Quarterly report', automatic: false, current: false, taken: Date.now() - 26 * 3_600_000, windows: 4, apps: ['Excel', 'Finder', 'Safari'] },
    ],
    offer: offer ? 2 : null,
    restore: null,
  };
  return mockSnaps;
}
const snapsChanged = () => snapListeners.forEach((f) => f());

export async function getSnapshots(): Promise<Snapshots> {
  return inTauri ? invoke<Snapshots>('snapshots') : JSON.parse(JSON.stringify(mockSnapshots()));
}

export async function watchSnapshots(onChange: () => void): Promise<() => void> {
  if (inTauri) return listen('snapshots', onChange);
  const mine = () => onChange(); // its own entry, so one listener's stop can't remove another's
  snapListeners.add(mine);
  return () => snapListeners.delete(mine);
}

export async function takeSnapshot(name: string): Promise<void> {
  if (inTauri) return void (await invoke('take_snapshot', { name: name || null }));
  const s = mockSnapshots();
  s.snapshots = s.snapshots.filter((x) => !name || x.name?.toLowerCase() !== name.toLowerCase());
  s.snapshots.unshift({ id: Date.now(), name: name || null, automatic: false, current: false, taken: Date.now(), windows: 9, apps: ['Safari', 'Notes'] });
  snapsChanged();
}

export async function restoreSnapshot(id: number, closeUnused: boolean): Promise<void> {
  if (inTauri) return invoke('restore_snapshot', { id, closeUnused });
  const s = mockSnapshots();
  s.offer = null;
  s.restore = { snapshot: id, total: 9, placed: 8, done: true, missing: [{ app: 'Terminal', title: 'build', why: "The app didn't open this window again." }], closing: closeUnused ? ['Mail'] : [] };
  snapsChanged();
}

export async function deleteSnapshot(id: number): Promise<void> {
  if (inTauri) return invoke('delete_snapshot', { id });
  const s = mockSnapshots();
  s.snapshots = s.snapshots.filter((x) => x.id !== id);
  snapsChanged();
}

export async function dismissSnapshot(id: number): Promise<void> {
  if (inTauri) return invoke('dismiss_snapshot', { id });
  mockSnapshots().offer = null;
  snapsChanged();
}

let mockSignIn = false;
export async function startsAtSignIn(): Promise<boolean> {
  return inTauri ? invoke<boolean>('starts_at_sign_in') : mockSignIn;
}

export async function setStartsAtSignIn(on: boolean): Promise<void> {
  if (inTauri) return invoke('set_starts_at_sign_in', { on });
  mockSignIn = on;
}
