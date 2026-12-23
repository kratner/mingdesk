#!/usr/bin/env node
import { runCli } from './kit/cli.ts';
import { TOOLS } from './tools.ts';

await runCli({ bin: 'mingdesk', tools: TOOLS, intro: 'mingdesk: your windows and desk snapshots from the terminal. MingDesk must be running.' });
