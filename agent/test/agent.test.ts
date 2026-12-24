// The CLI and the MCP server against MingDesk's real pipe/socket code, serving made-up windows (agent.rs,
// serve_for_the_agent_tests). Needs Rust; touches none of your windows.
import { after, before, test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { ask } from '../client.ts';
import { runCommand } from '../kit/cli.ts';
import { startMcp } from '../kit/testing.ts';
import { TOOLS } from '../tools.ts';

const name = `mingdesk-test-${process.pid}`;
process.env.MINGDESK_ADDRESS = process.platform === 'win32' ? `\\\\.\\pipe\\${name}` : join(tmpdir(), `${name}.sock`);
const cli = (line: string) => runCommand({ bin: 'mingdesk', tools: TOOLS, intro: '' }, line.split(' '));
let server: ChildProcess;

before(async () => {
  await assert.rejects(ask('status'), /isn't running/);
  server = spawn('cargo', ['test', '--lib', '--', '--ignored', 'serve_for_the_agent_tests'], {
    cwd: fileURLToPath(new URL('../../src-tauri', import.meta.url)),
    env: { ...process.env, MINGDESK_SERVE: '60' }, stdio: ['pipe', 'ignore', 'ignore'],
  });
  for (let i = 0; ; i++) {
    try { await ask('status'); return; } catch (e) { if (i > 600) throw e; }
    await new Promise((r) => setTimeout(r, 200));
  }
});
// Closing stdin ends the server, which cleans up its temp folder.
after(() => new Promise<void>((r) => {
  if (server.exitCode !== null) return r();
  server.on('exit', () => r());
  server.stdin!.end();
}));

test('the command line lists, finds and focuses windows', async () => {
  assert.match(await cli('ls'), /Display one \(main\)\n.*Notes: shopping\n.*Mail: inbox/);
  assert.match(await cli('windows search inbox'), /^ +2 {2}Mail: inbox$/);
  assert.equal(await cli('window focus 2'), 'Focused.');
  await assert.rejects(cli('window focus 77'), /nothing with id 77/);
});

test('a snapshot is taken, restored and deleted', async () => {
  const { id } = JSON.parse(await cli('snapshot save My desk --json'));
  assert.match(await cli('snapshots list'), /2 windows {2}My desk/);
  assert.equal(await cli(`snapshot restore ${id}`), '2 of 2 windows in place.');
  assert.equal(await cli('snapshot save my desk'), `Updated snapshot ${id}.`);
  assert.equal(await cli('layout switch MY DESK'), '2 of 2 windows in place.');
  await assert.rejects(cli('layout switch nope'), /Saved: my desk/);
  assert.equal(await cli(`snapshot delete ${id}`), 'Deleted.');
  await assert.rejects(cli(`snapshot show ${id}`), /no snapshot/);
});

test('many requests at once all get their own answer', async () => {
  const found = await Promise.all(Array.from({ length: 40 }, (_, i) => ask<any[]>('search', { query: i % 2 ? 'inbox' : 'shopping' })));
  found.forEach((f, i) => assert.equal(f[0].id, i % 2 ? 2 : 1));
});

test('agents get the same tools, without closing windows or deleting snapshots', async () => {
  const mcp = await startMcp(fileURLToPath(new URL('../mcp.ts', import.meta.url)));
  try {
    const tools = (await mcp.tools()).map((t) => t.name);
    assert.ok(tools.includes('mingdesk_snapshot_restore'));
    assert.ok(!tools.some((t) => /close|delete|only/.test(t)));
    const r = await mcp.call('mingdesk_desk_list');
    assert.equal(r.json.displays[0].windows.length, 2);
    assert.equal((await mcp.call('mingdesk_window_focus', { window: 77 })).isError, true);
  } finally { await mcp.close(); }
});
