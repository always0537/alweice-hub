// Read-only access to the files on a machine.
import { UserError } from './errors.ts';
import type { HostOps } from './host/types.ts';
import type { FileEntry, FileView } from '../src/types.ts';

export const TEXT_MAX = 1024 * 1024;
export const IMAGE_MAX = 20 * 1024 * 1024;
const SNIFF = 8000;

const IMAGE_TYPES: Record<string, string> = {
  png: 'image/png',
  jpg: 'image/jpeg',
  jpeg: 'image/jpeg',
  gif: 'image/gif',
  webp: 'image/webp',
  avif: 'image/avif',
  bmp: 'image/bmp',
  ico: 'image/x-icon',
  svg: 'image/svg+xml',
};

const HIDDEN = new Set(['.git', 'node_modules']);

export const imageType = (path: string) => IMAGE_TYPES[path.split('.').pop()?.toLowerCase() ?? ''];

/** An absolute path on the machine (~ is expanded) */
export function resolveAbsolute(host: HostOps, raw: unknown): string {
  if (typeof raw !== 'string' || !raw.trim() || raw.includes('\0')) throw new UserError(400, 'error.badPath');
  return host.resolvePath(raw);
}

const byName = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

export async function listFolder(host: HostOps, raw: unknown): Promise<FileEntry[]> {
  const path = resolveAbsolute(host, raw);
  const here = await host.stat(path);
  if (!here) throw new UserError(404, 'error.fileNotFound', { path });
  if (!here.dir) throw new UserError(400, 'error.notAFolder', { path });
  let entries;
  try {
    entries = await host.listEntries(path);
  } catch {
    throw new UserError(403, 'error.dirForbidden', { path });
  }
  return entries
    .filter((e) => !HIDDEN.has(e.name))
    .map((e) => ({ name: e.name, path: host.join(path, e.name), dir: e.dir, size: e.size, mtime: e.mtime }))
    .sort((a, b) => Number(b.dir) - Number(a.dir) || byName.compare(a.name, b.name));
}

async function fileAt(host: HostOps, raw: unknown) {
  const path = resolveAbsolute(host, raw);
  const entry = await host.stat(path);
  if (!entry) throw new UserError(404, 'error.fileNotFound', { path });
  if (entry.dir) throw new UserError(400, 'error.notAFile', { path });
  return { path, entry };
}

export async function readFileView(host: HostOps, raw: unknown): Promise<FileView> {
  const { path, entry } = await fileAt(host, raw);
  const base = { path, size: entry.size, mtime: entry.mtime };
  const mime = imageType(path);
  if (mime) return entry.size > IMAGE_MAX ? { kind: 'tooLarge', ...base, limit: IMAGE_MAX } : { kind: 'image', ...base, mime };
  const read = await host.readBytes(path, TEXT_MAX);
  if (!read) throw new UserError(403, 'error.fileForbidden', { path });
  if (read.data.subarray(0, SNIFF).includes(0)) return { kind: 'binary', ...base };
  const truncated = read.size > read.data.length;
  let text = new TextDecoder('utf-8').decode(read.data);
  // A cut can land in the middle of a character or line; end at the last whole line
  if (truncated) text = text.slice(0, Math.max(0, text.lastIndexOf('\n') + 1));
  return { kind: 'text', ...base, text, truncated };
}

/** The bytes of an image, for <img src> */
export async function readImage(host: HostOps, raw: unknown): Promise<{ data: Uint8Array; mime: string }> {
  const { path, entry } = await fileAt(host, raw);
  const mime = imageType(path);
  if (!mime) throw new UserError(400, 'error.notAnImage', { path });
  if (entry.size > IMAGE_MAX) throw new UserError(413, 'error.fileTooLarge', { path });
  const read = await host.readBytes(path, IMAGE_MAX);
  if (!read) throw new UserError(403, 'error.fileForbidden', { path });
  return { data: read.data, mime };
}
