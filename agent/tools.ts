// What scripts and agents can do with MingDesk. The CLI and the MCP server both come from this list.
import { z } from 'zod';
import { tool } from './kit/tool.ts';
import { ask } from './client.ts';

const line = (w: any) =>
  `${String(w.id).padStart(10)}  ${w.app}: ${w.title || '(no title)'}${w.minimized ? ' [minimized]' : ''}${w.onCurrentDesktop ? '' : ' [other desktop]'}`;
const slim = (w: any) => ({
  id: w.id, app: w.app, title: w.title, frame: w.frame, minimized: w.minimized,
  focused: w.focused, onCurrentDesktop: w.onCurrentDesktop,
});
const when = (ms: number) => new Date(ms).toLocaleString();
const window = { window: z.number().int().describe('The window id, from desk.list or windows.search') };
const snapshot = { id: z.number().int().describe('The snapshot id, from snapshots.list') };
/** Starts a restore and waits for its result. */
async function restore(id: number, closeUnused = false) {
  await ask('restore', { id, closeUnused });
  for (;;) {
    await new Promise((r) => setTimeout(r, 150));
    const { restore } = await ask('snapshots');
    if (restore?.done) return restore;
  }
}
async function named(name: string): Promise<number> {
  const all = (await ask('snapshots')).snapshots.filter((s: any) => s.name);
  const hit = all.find((s: any) => s.name.toLowerCase() === name.trim().toLowerCase());
  if (!hit) throw new Error(`No layout is called "${name}". Saved: ${all.map((s: any) => s.name).join(', ') || 'none'}.`);
  return hit.id;
}
const restored = (r: any) => [
  `${r.placed} of ${r.total} windows in place.`,
  ...r.missing.map((m: any) => `  ${m.app}${m.title ? `, "${m.title}"` : ''}: ${m.why}`),
  ...(r.closing.length ? [`Asked to close: ${r.closing.join(', ')}.`] : []),
].join('\n');
const act = (kind: string) => async ({ window }: { window: number }) => {
  await ask('act', { action: { kind, window } });
  return { window, done: kind };
};

export const TOOLS = [
  tool({
    name: 'desk.list', title: 'List windows by display', readOnly: true, aliases: ['ls'],
    description: 'Every open window, by display, front-most first, with its id, app, title and frame.',
    input: {},
    run: async () => {
      const d = await ask('desk');
      return {
        displays: d.displays.filter((x: any) => x.connected).map((x: any) => ({ name: x.name, main: x.main, frame: x.frame, windows: x.windows.map(slim) })),
        offscreen: d.offscreen.map(slim),
      };
    },
    text: (d: any) => [
      ...d.displays.flatMap((x: any) => [`${x.name}${x.main ? ' (main)' : ''}`, ...x.windows.map(line)]),
      ...(d.offscreen.length ? ['Off-screen', ...d.offscreen.map(line)] : []),
    ].join('\n'),
  }),
  tool({
    name: 'windows.search', title: 'Search windows', readOnly: true, rest: 'query',
    description: 'Open windows whose app or title matches, best match first.',
    input: { query: z.string().min(1) },
    run: async ({ query }) => (await ask<any[]>('search', { query })).map(slim),
    text: (ws: any[]) => ws.map(line).join('\n') || 'No window matches.',
  }),
  tool({
    name: 'window.focus', title: 'Focus a window', readOnly: false, positional: ['window'],
    description: 'Brings a window to the front and gives it keyboard focus, restoring it if minimized. Interrupts what the person is typing in.',
    input: window, run: act('focus'), text: () => 'Focused.',
  }),
  tool({
    name: 'window.minimize', title: 'Minimize a window', readOnly: false, positional: ['window'],
    description: 'Minimizes a window.',
    input: window, run: act('minimize'), text: () => 'Minimized.',
  }),
  tool({
    // CLI only: an app may lose work when its window closes, so that's left to the person.
    name: 'window.close', title: 'Close a window', readOnly: false, positional: ['window'], mcp: false,
    description: 'Asks a window to close, as its close button does; the app may ask to save first.',
    input: window, run: act('close'), text: () => 'Asked it to close.',
  }),
  tool({
    name: 'snapshots.list', title: 'List desk snapshots', readOnly: true,
    description: 'Saved desks, newest first. offer is the one from before the last restart, if it has not been restored or dismissed; restore is the restore running now or the last one\'s result.',
    input: {},
    run: async () => {
      const v = await ask('snapshots');
      return { ...v, snapshots: v.snapshots.map((s: any) => ({ ...s, taken: new Date(s.taken).toISOString() })) };
    },
    text: (v: any) => v.snapshots.map((s: any) =>
      `${String(s.id).padStart(4)}  ${when(Date.parse(s.taken))}  ${s.windows} windows  ${s.name ?? (s.automatic ? `automatic${s.current ? ', this session' : ''}` : 'snapshot')}${v.offer === s.id ? '  (before the last restart)' : ''}`,
    ).join('\n') || 'No snapshots yet.',
  }),
  tool({
    name: 'snapshot.show', title: 'Show a snapshot', readOnly: true, positional: ['id'],
    description: 'Every window a snapshot holds: app, title, frame, and the folder for File Explorer windows.',
    input: snapshot,
    run: async ({ id }) => ask('snapshot', { id }),
    text: (s: any) => s.windows.map((w: any) => `${w.app}: ${w.title}${w.folder ? ` (${w.folder})` : ''}`).join('\n'),
  }),
  tool({
    name: 'snapshot.save', title: 'Save a snapshot', aliases: ['snapshot.take'], readOnly: false, rest: 'name',
    description: 'Saves which apps are open and where their windows sit, so the desk can be put back after a restart. Not document contents. With a name it is a layout to switch to; saving under an existing name replaces that one.',
    input: { name: z.string().optional() },
    run: async ({ name }) => ask('take', { name: name ?? null }),
    text: (r: any) => `${r.updated ? 'Updated' : 'Saved'} snapshot ${r.id}.`,
  }),
  tool({
    name: 'snapshot.restore', title: 'Restore a snapshot', readOnly: false, positional: ['id'],
    description: 'Starts the apps in a snapshot that are not open and moves windows to where they were; closes nothing. Rearranges the person\'s screen, so do it only when they ask. Takes up to a minute; returns what did not come back.',
    input: snapshot,
    run: async ({ id }) => restore(id),
    text: restored,
  }),
  tool({
    name: 'layout.switch', title: 'Switch layout', readOnly: false, rest: 'name',
    description: 'Restores the snapshot saved under a name. Quick when its apps are open; starts any that are not; closes nothing. Rearranges the person\'s screen, so do it only when they ask.',
    input: { name: z.string().min(1) },
    run: async ({ name }) => restore(await named(name)),
    text: restored,
  }),
  tool({
    // CLI only, like window.close.
    name: 'layout.only', title: 'Switch layout and close unused apps', readOnly: false, rest: 'name', mcp: false,
    description: 'Like layout switch, then asks every app the layout does not have to close; an app may ask to save first.',
    input: { name: z.string().min(1) },
    run: async ({ name }) => restore(await named(name), true),
    text: restored,
  }),
  tool({
    // CLI only: it can't be undone.
    name: 'snapshot.delete', title: 'Delete a snapshot', readOnly: false, positional: ['id'], mcp: false,
    description: 'Deletes a snapshot for good.',
    input: snapshot,
    run: async ({ id }) => { await ask('delete', { id }); return { deleted: id }; },
    text: () => 'Deleted.',
  }),
];
