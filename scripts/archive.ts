// Archives with explicit file modes, so Linux and macOS packages built on Windows keep their executable bits
import { gzipSync } from 'node:zlib';

export type Entry = { path: string; data: Uint8Array; mode: number } | { path: string; dir: true };

const enc = new TextEncoder();

function octal(n: number, width: number) {
  return n.toString(8).padStart(width - 1, '0') + '\0';
}

function header(name: string, size: number, mode: number, type: string): Buffer {
  const h = Buffer.alloc(512);
  h.write(name, 0, 100, 'utf8');
  h.write(octal(mode, 8), 100);
  h.write(octal(0, 8), 108);
  h.write(octal(0, 8), 116);
  h.write(octal(size, 12), 124);
  h.write(octal(Math.floor(Date.now() / 1000), 12), 136);
  h.write('        ', 148);
  h.write(type, 156);
  h.write('ustar\0' + '00', 257);
  let sum = 0;
  for (const b of h) sum += b;
  h.write(octal(sum, 7) + ' ', 148);
  return h;
}

const pad = (n: number) => Buffer.alloc((512 - (n % 512)) % 512);

function paxRecord(key: string, value: string) {
  const body = ` ${key}=${value}\n`;
  let len = Buffer.byteLength(body) + 1;
  while (String(len).length + Buffer.byteLength(body) !== len) len++;
  return `${len}${body}`;
}

export function tarGz(entries: Entry[]): Buffer {
  const parts: Buffer[] = [];
  for (const e of entries) {
    const name = 'dir' in e ? `${e.path}/` : e.path;
    if (Buffer.byteLength(name) > 100) {
      const pax = enc.encode(paxRecord('path', name));
      parts.push(header('PaxHeader', pax.length, 0o644, 'x'), Buffer.from(pax), pad(pax.length));
    }
    const short = name.slice(0, 100);
    if ('dir' in e) parts.push(header(short, 0, 0o755, '5'));
    else parts.push(header(short, e.data.length, e.mode, '0'), Buffer.from(e.data), pad(e.data.length));
  }
  parts.push(Buffer.alloc(1024));
  return gzipSync(Buffer.concat(parts), { level: 9 });
}
