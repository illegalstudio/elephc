#!/usr/bin/env node
// Minimal DAP proxy used by the VS Code smoke extension.
//
// The smoke harness starts it with ELEPHC_BIN/ELEPHC_SMOKE_PROGRAM/
// ELEPHC_SMOKE_DIR and a precompiled binary. A normal launch configuration
// instead supplies `program` (and optionally `cwd`) in the DAP `launch`
// request, so that path is buffered until launch arrives and then handed to
// `elephc debug --dap`.
const { spawn } = require('child_process');

const elephc = process.env.ELEPHC_BIN || 'elephc';
const smokeProgram = process.env.ELEPHC_SMOKE_PROGRAM;
const smokeDir = process.env.ELEPHC_SMOKE_DIR;

let child;
let started = false;

function start(args, cwd, buffered) {
  if (started) return;
  started = true;
  child = spawn(elecph, args, {
    cwd,
    stdio: ['pipe', 'pipe', 'inherit'],
  });
  child.on('error', error => {
    console.error('cannot start elephc debug adapter:', error.message);
    process.exit(1);
  });
  child.on('exit', code => process.exit(code === null ? 1 : code));
  if (buffered && buffered.length > 0) child.stdin.write(buffered);
  child.stdout.pipe(process.stdout);
  process.stdin.pipe(child.stdin);
  process.stdin.resume();
}

if (smokeProgram) {
  // Smoke mode: the fixture is already compiled, so no launch request is needed.
  start(['debug', '--dap', smokeProgram], smokeDir || process.cwd());
} else {
  let pending = Buffer.alloc(0);
  let buffered = [];
  let launched = false;

  const onData = chunk => {
    pending = Buffer.concat([pending, chunk]);
    for (;;) {
      const headerEnd = pending.indexOf('\r\n\r\n');
      if (headerEnd < 0) break;
      const header = pending.slice(0, headerEnd).toString('ascii');
      const match = /(?:^|\r\n)Content-Length:\s*(\d+)/i.exec(header);
      if (!match) {
        console.error('elephc debug adapter: DAP frame without Content-Length');
        process.exit(1);
      }
      const length = Number(match[1]);
      const bodyStart = headerEnd + 4;
      if (pending.length < bodyStart + length) break;
      const raw = pending.slice(0, bodyStart + length);
      pending = pending.slice(bodyStart + length);
      buffered.push(raw);
      let message;
      try {
        message = JSON.parse(raw.slice(bodyStart).toString('utf8'));
      } catch (error) {
        console.error('elephc debug adapter: invalid DAP JSON:', error.message);
        process.exit(1);
      }
      if (message.type === 'request' && message.command === 'launch') {
        const program = message.arguments && message.arguments.program;
        if (!program) {
          console.error('elephc debug adapter: launch request has no program');
          process.exit(1);
        }
        launched = true;
        process.stdin.pause();
        process.stdin.removeListener('data', onData);
        const cwd = (message.arguments && message.arguments.cwd) || process.cwd();
        const extra = pending.length > 0 ? [pending] : [];
        const frames = Buffer.concat(buffered.concat(extra));
        buffered = [];
        pending = Buffer.alloc(0);
        start(['debug', '--dap', program], cwd, frames);
        return;
      }
    }
  };

  process.stdin.on('data', onData);
  process.stdin.on('end', () => {
    if (!launched) {
      console.error('elephc debug adapter: stdin ended before launch');
      process.exit(1);
    }
  });
  process.stdin.resume();
}
