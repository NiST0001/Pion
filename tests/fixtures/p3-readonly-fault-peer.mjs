// Explicit opt-in G1 fault peer: Node builtins only; runtime-entry is a mode label,
// never imported. No SDK, credentials, model, Agent tools or network operations.
import { spawn } from 'node:child_process';
import { existsSync, unlinkSync, watch, writeFileSync } from 'node:fs';
import { basename, isAbsolute, join } from 'node:path';
import { isDeepStrictEqual } from 'node:util';

function record(root, name, value = 'fixture\n') {
  writeFileSync(join(root, name), value, { flag: 'wx' });
}
function gate(root, name, done) {
  let finished = false;
  const check = () => {
    if (!finished && existsSync(join(root, name))) {
      finished = true;
      watcher.close();
      done();
    }
  };
  const watcher = watch(root, check);
  check(); // Also cover creation before watch registration.
  return () => { finished = true; watcher.close(); };
}

// The sole descendant is another instance of this exact fixture. It inherits only
// stderr and private IPC; disconnect is caused by the fixture parent's exit.
if (process.argv[2] === '--stderr-descendant') {
  const root = process.argv[3];
  if (process.argv.length !== 4 || !isAbsolute(root) || !process.send) throw Error('explicit descendant root/IPC required');
  let parentExited = false;
  let released = false;
  let closed = false;
  const finish = () => {
    if (closed || !parentExited || !released) return;
    closed = true;
    cancel();
    clearTimeout(watchdog);
    record(root, 'descendant-released');
    process.stderr.end(() => process.exit(0));
  };
  const cancel = gate(root, 'release-stderr', () => { released = true; finish(); });
  const watchdog = setTimeout(() => {
    // Bound a failed test's own descendant; this is failure evidence, not a receipt.
    record(root, 'descendant-watchdog');
    cancel();
    process.exit(2);
  }, 20_000);
  process.once('disconnect', () => {
    parentExited = true;
    record(root, 'parent-exited-stderr-held');
    finish();
  });
  process.send('holding-stderr');
} else {
  const args = process.argv.slice(2);
  const flags = ['--user-data', '--sdk-agent-dir', '--node', '--runtime-entry'];
  if (args.length !== 9 || args[8] !== '--read-only' ||
      flags.some((flag, i) => args[2 * i] !== flag || !isAbsolute(args[2 * i + 1]))) {
    throw Error('explicit private paths and --read-only required');
  }
  const [root, sdk, node, runtime] = flags.map((_, i) => args[2 * i + 1]);
  if (process.env.HOME !== root || process.env.PI_CODING_AGENT_DIR !== sdk) {
    throw Error('private fixture environment required');
  }
  const mode = basename(runtime);
  if (!['old-ready.mjs', 'truncated-eof.mjs', 'delayed-response.mjs', 'inherited-stderr.mjs', 'gated-ready.mjs'].includes(mode)) {
    throw Error('unknown explicit runtime-entry mode');
  }
  const marker = join(root, 'fixture-owned-marker');
  record(root, 'fixture-owned-marker');
  const hello = { kind: 'desktop-hello', bootstrap: 1,
    versions: [{ major: 1, minor: 0, supported: ['control', 'agent'], required: ['control', 'agent'] }] };
  const selected = { kind: 'desktop-selected', major: 1, minor: 0, families: ['agent', 'control'] };
  const send = (value) => {
    const payload = Buffer.from(JSON.stringify(value));
    const header = Buffer.alloc(4);
    header.writeUInt32BE(payload.length);
    process.stdout.write(Buffer.concat([header, payload]));
  };
  let phase = 'hello';
  let buffered = Buffer.alloc(0);
  let requestSeen = false;
  let ending = false;
  const end = () => { ending = true; process.stdin.pause(); process.stdout.end(() => process.exit(0)); };
  const receive = (message) => {
    if (phase === 'hello') {
      if (!isDeepStrictEqual(message, hello)) throw Error('expected G1 hello');
      send(hello); send(selected); phase = 'accept';
    } else if (phase === 'accept') {
      if (!isDeepStrictEqual(message, { ...selected, kind: 'desktop-accept' })) throw Error('expected G1 accept');
      if (mode === 'gated-ready.mjs') {
        // Exact accept reached the child; hold Ready independently of Rust's wait.
        phase = 'await-ready';
        record(root, 'accept-received-ready-held');
        gate(root, 'release-ready', () => {
          if (phase !== 'await-ready' || ending) throw Error('ready gate outlived startup');
          send({ kind: 'ready', agentEnabled: false, readOnly: true });
          phase = 'ready';
          record(root, 'readonly-ready-sent');
        });
      } else {
        if (mode === 'old-ready.mjs') {
          record(root, 'legacy-ready-before-send', JSON.stringify({ kind: 'ready', agentEnabled: true }));
        }
        send(mode === 'old-ready.mjs' ? { kind: 'ready', agentEnabled: true } :
          { kind: 'ready', agentEnabled: false, readOnly: true });
        phase = 'ready';
      }
    } else if (message.kind === 'request') {
      if (mode === 'gated-ready.mjs') record(root, 'unexpected-business-request');
      if (mode !== 'delayed-response.mjs' || requestSeen || message.method !== 'control.status' ||
          message.params !== null || !Number.isSafeInteger(message.id) || message.id <= 0) throw Error('unexpected request');
      requestSeen = true;
      record(root, 'request-received', JSON.stringify({ id: message.id }));
      gate(root, 'release-response', () => {
        // Exactly one original request is answered after the caller's wait ends.
        send({ kind: 'response', id: message.id, ok: true, value: { fixture: 'original-request' } });
      });
    } else if (message.kind === 'shutdown') {
      if (phase !== 'ready' || !isDeepStrictEqual(message, { kind: 'shutdown' })) throw Error('expected ready-phase exact shutdown');
      // Retire before any asynchronous descendant acknowledgement; duplicates fail.
      phase = 'stopping';
      if (mode === 'gated-ready.mjs') record(root, 'shutdown-after-readonly-ready');
      if (mode === 'inherited-stderr.mjs') {
        const child = spawn(node, [process.argv[1], '--stderr-descendant', root], {
          env: { HOME: root, PI_CODING_AGENT_DIR: sdk }, stdio: ['ignore', 'ignore', 2, 'ipc'],
        });
        child.once('error', () => process.exit(2));
        child.once('message', (value) => {
          if (value !== 'holding-stderr') throw Error('descendant did not hold stderr');
          unlinkSync(marker); send({ kind: 'stopped' }); end();
        });
      } else if (mode === 'truncated-eof.mjs') {
        send({ kind: 'stopped' });
        // A valid stopped alone supplies no clean framing/EOF receipt.
        process.stdout.write(Buffer.from([0, 0, 0, 8, 123]));
        end();
      } else {
        unlinkSync(marker); send({ kind: 'stopped' }); end();
      }
    } else throw Error('unexpected G1 message');
  };
  process.stdin.on('data', (chunk) => {
    buffered = Buffer.concat([buffered, chunk]);
    while (buffered.length >= 4) {
      const size = buffered.readUInt32BE(0);
      if (!size || size > 1024 * 1024) throw Error('frame budget');
      if (buffered.length < size + 4) break;
      const value = JSON.parse(buffered.subarray(4, size + 4).toString('utf8'));
      buffered = buffered.subarray(size + 4);
      receive(value);
    }
  });
  process.stdin.once('end', () => { if (!ending) end(); });
}
