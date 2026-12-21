// Test double for collector/index.mjs: NDJSON snapshots on stdout, JSON commands on stdin.
import readline from 'node:readline';

const emit = (obj) => process.stdout.write(`${JSON.stringify(obj)}\n`);
process.stdout.write('glog-like noise that is not JSON\n');
emit({ type: 'snapshot', data: { pid: process.pid, poll: process.env.ISLAND_POLL_MS } });
const timer = setInterval(() => emit({ type: 'snapshot', data: { pid: process.pid } }), 200);

const rl = readline.createInterface({ input: process.stdin });
rl.on('close', () => process.exit(0));
rl.on('line', (line) => {
  const msg = JSON.parse(line);
  if (msg.cmd === 'refresh') emit({ type: 'snapshot', data: { pid: process.pid, refreshed: true } });
  if (msg.cmd === 'setInterval') emit({ type: 'snapshot', data: { pid: process.pid, interval: msg.seconds } });
  if (msg.cmd === 'installHooks') emit({ type: 'hookInstallResult', ok: true, message: `hooks ok (uninstall=${msg.uninstall})` });
  if (msg.cmd === 'accounts') emit({ type: 'commandResult', requestId: msg.requestId, ok: true, message: `op=${msg.op}` });
  if (msg.cmd === 'silent') return;
  if (msg.cmd === 'crash') {
    clearInterval(timer);
    process.stderr.write('boom\n');
    process.exit(3);
  }
});
