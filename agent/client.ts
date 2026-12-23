// Talks to the running MingDesk over its local pipe (Windows) or socket (src-tauri/src/agent.rs).
import { connect } from 'node:net';
import { homedir, userInfo } from 'node:os';
import { join } from 'node:path';

const TIMEOUT_MS = 20_000;

export function address(): string {
  if (process.env.MINGDESK_ADDRESS) return process.env.MINGDESK_ADDRESS;
  if (process.platform === 'win32') {
    return `\\\\.\\pipe\\mingdesk-${(process.env.USERNAME ?? userInfo().username).toLowerCase()}`;
  }
  const id = 'live.fourounces.mingdesk';
  return process.platform === 'darwin'
    ? join(homedir(), 'Library/Application Support', id, 'agent.sock')
    : join(process.env.XDG_CONFIG_HOME ?? join(homedir(), '.config'), id, 'agent.sock');
}

export function ask<T = any>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  return new Promise((resolve, reject) => {
    const socket = connect(address());
    let text = '';
    socket.setEncoding('utf8');
    socket.setTimeout(TIMEOUT_MS, () => socket.destroy(new Error("MingDesk didn't answer.")));
    socket.on('connect', () => socket.write(JSON.stringify({ cmd, ...args }) + '\n'));
    socket.on('data', (d) => {
      text += d;
      if (!text.endsWith('\n')) return;
      socket.destroy();
      const reply = JSON.parse(text);
      if ('error' in reply) reject(new Error(reply.error));
      else resolve(reply.ok);
    });
    socket.on('error', (e: NodeJS.ErrnoException) =>
      reject(['ENOENT', 'ECONNREFUSED'].includes(e.code ?? '') ? new Error("MingDesk isn't running (or is older than 0.3.0). Open it and try again.") : e));
    socket.on('close', () => reject(new Error('MingDesk closed the connection without answering.')));
  });
}
