import { execFile, spawn } from 'node:child_process';
import { open, readdir, readFile, stat } from 'node:fs/promises';
import { homedir } from 'node:os';
import { basename, dirname, extname, join, parse, resolve } from 'node:path';
import type { DirEntry, HostOps, HostProcess } from './types.ts';

const isWin = process.platform === 'win32';

function run(file: string, args: string[], timeoutMs: number): Promise<string> {
  // .cmd/.bat need a shell on Windows. Safe only because file comes from which() and args are hard-coded
  const viaShell = isWin && /^\.(cmd|bat)$/i.test(extname(file));
  const [cmd, argv] = viaShell ? [[`"${file}"`, ...args].join(' '), []] : [file, args];
  return new Promise((done) => {
    execFile(cmd, argv, { timeout: timeoutMs, windowsHide: true, shell: viaShell }, (err, stdout) =>
      done(err ? '' : String(stdout)),
    );
  });
}

function spawnProcess(file: string, args: string[], opts: { cwd: string; env: Record<string, string | undefined> }): HostProcess {
  const viaShell = isWin && /^\.(cmd|bat)$/i.test(extname(file));
  const [cmd, argv] = viaShell ? [[`"${file}"`, ...args].join(' '), []] : [file, args];
  const child = spawn(cmd, argv, { cwd: opts.cwd, env: opts.env, shell: viaShell, windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] });
  const lineCbs: ((l: string) => void)[] = [];
  let buf = '';
  child.stdout.setEncoding('utf8').on('data', (d: string) => {
    buf += d;
    let i: number;
    while ((i = buf.indexOf('\n')) >= 0) {
      const line = buf.slice(0, i).replace(/\r$/, '');
      buf = buf.slice(i + 1);
      if (line.trim()) for (const cb of lineCbs) cb(line);
    }
  });
  // EPIPE after the child exits; onExit reports it
  child.stdin.on('error', () => {});
  return {
    writeLine: (line) => void (child.stdin.writable && child.stdin.write(line + '\n')),
    onLine: (cb) => void lineCbs.push(cb),
    onStderr: (cb) => void child.stderr.setEncoding('utf8').on('data', cb),
    onExit(cb) {
      let done = false;
      child.on('error', (e) => !done && ((done = true), cb(null, e)));
      child.on('exit', (code) => !done && ((done = true), cb(code)));
    },
    kill: () => void child.kill(),
  };
}

async function statOf(p: string) {
  try {
    return await stat(p);
  } catch {
    return undefined;
  }
}

async function entryOf(p: string, name: string): Promise<DirEntry | undefined> {
  const s = await statOf(p);
  if (!s) return undefined;
  return { name, dir: s.isDirectory(), size: s.isDirectory() ? 0 : s.size, mtime: s.mtimeMs };
}

const normalize = (p: string) => {
  const r = resolve(p);
  const trimmed = r === parse(r).root ? r : r.replace(/[\\/]+$/, '');
  return isWin ? trimmed.toLowerCase() : trimmed;
};

export const localHost: HostOps = {
  platform: process.platform,
  homeDir: homedir(),
  env: () => ({ ...process.env }),

  async which(command) {
    const out = await run(isWin ? 'where.exe' : 'which', [command], 5000);
    const hits = out.split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
    // where.exe also lists extensionless shell scripts, which Windows cannot execute
    return isWin ? hits.find((h) => /\.(exe|cmd|bat)$/i.test(h)) : hits[0];
  },

  run,
  spawn: spawnProcess,

  isDir: async (p) => (await statOf(p))?.isDirectory() ?? false,
  isFile: async (p) => (await statOf(p))?.isFile() ?? false,

  async readText(p) {
    try {
      return await readFile(p, 'utf8');
    } catch {
      return undefined;
    }
  },

  async listDirs(p) {
    const entries = await readdir(p, { withFileTypes: true });
    return entries
      .filter((e) => e.isDirectory())
      .map((e) => e.name)
      .sort((a, b) => a.localeCompare(b, undefined, { sensitivity: 'base' }));
  },

  async listEntries(p) {
    const names = await readdir(p);
    const entries = await Promise.all(names.map((name) => entryOf(join(p, name), name)));
    return entries.filter((e): e is DirEntry => e !== undefined);
  },

  async readBytes(p, maxBytes) {
    let file;
    try {
      file = await open(p, 'r');
      const { size } = await file.stat();
      const data = new Uint8Array(Math.min(size, maxBytes));
      let read = 0;
      while (read < data.length) {
        const { bytesRead } = await file.read(data, read, data.length - read, read);
        if (bytesRead === 0) break;
        read += bytesRead;
      }
      return { data: data.subarray(0, read), size };
    } catch {
      return undefined;
    } finally {
      await file?.close();
    }
  },

  stat: (p) => entryOf(p, basename(p)),

  async roots() {
    if (!isWin) return ['/'];
    const letters = 'CDEFGHIJKLMNOPQRSTUVWXYZ'.split('');
    const found = await Promise.all(letters.map(async (l) => ((await statOf(`${l}:\\`))?.isDirectory() ? `${l}:\\` : null)));
    return found.filter((r): r is string => r !== null);
  },

  resolvePath: (p) => resolve(p.trim().replace(/^~(?=$|[\\/])/, homedir())),

  parentOf(p) {
    const r = resolve(p);
    const up = dirname(r);
    return up === r ? null : up;
  },

  join,
  samePath: (a, b) => normalize(a) === normalize(b),
};
