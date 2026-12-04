// The desktop app starts this with utilityProcess.fork: no argv, settings come from the environment
import { appendFileSync, mkdirSync } from 'node:fs';
import { dirname } from 'node:path';
import { DEFAULT_PORT, logFile } from './config.ts';
import { serve } from './serve.ts';

function log(line: string) {
  mkdirSync(dirname(logFile()), { recursive: true });
  appendFileSync(logFile(), `${new Date().toISOString()} desktop core: ${line}\n`);
}

/** A whole number in range, or null */
function int(value: string, min: number, max: number): number | null {
  const n = Number(value);
  return /^\d+$/.test(value) && n >= min && n <= max ? n : null;
}

const rawPort = process.env.ALWEICE_HUB_PORT;
const rawParent = process.env.ALWEICE_HUB_PARENT_PID;
const port = rawPort ? int(rawPort, 1, 65535) : DEFAULT_PORT;
const parentPid = rawParent ? int(rawParent, 1, Number.MAX_SAFE_INTEGER) : undefined;

if (port === null) {
  log(`ALWEICE_HUB_PORT must be a number from 1 to 65535, not ${JSON.stringify(rawPort)}`);
  process.exit(1);
} else if (parentPid === null) {
  log(`ALWEICE_HUB_PARENT_PID must be a process id, not ${JSON.stringify(rawParent)}`);
  process.exit(1);
} else {
  const r = await serve(port, { parentPid });
  if (!r.ok) {
    log(r.error.code === 'EADDRINUSE' ? `port ${port} is used by another program` : r.error.message);
    process.exit(1);
  }
}
