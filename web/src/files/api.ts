// The core's file routes (PRD-37) for any machine: reading folders and files, the addresses of
// raw files and downloads, and the links of file tabs. Errors come as `request` throws them; an
// older remote Hub without these routes answers `NOT_FOUND`, which the caller reads.
import {
  type MachineId,
  machinePath,
  request,
  SLOW_TIMEOUT_MS,
  TIMEOUT_MS,
} from '../api'
import { machineOf } from '../machines'

export interface DirEntry {
  name: string
  kind: 'dir' | 'file'
  hidden: boolean
}

/** One page of a folder, sorted as a whole: pages with the same `mtime` fit together. */
export interface DirPage {
  path: string
  parent: string | null
  roots: string[]
  total: number
  offset: number
  entries: DirEntry[]
  mtime: number
}

export interface StatItem {
  path: string
  kind: 'file' | 'dir' | 'missing'
  size?: number
  mtime?: number
}

/** A piece of a file; `kind` and `encoding` come only with the first one (offset 0). */
export interface Chunk {
  bytes: Uint8Array
  size: number
  mtime: number
  kind?: 'text' | 'binary' | 'empty'
  encoding?: string
}

export type FilesSupport = 'ok' | 'offline' | 'outdated'

/** The most paths, and body bytes, one stat request may carry. */
const STAT_PATHS = 200
const STAT_BYTES = 49152

/** Another machine answers through its forward, which can take longer. */
const timeoutOf = (m: MachineId) => (m === 'local' ? TIMEOUT_MS : SLOW_TIMEOUT_MS)

const bytesOf = (text: string) => new TextEncoder().encode(text).length

/** A page of the folder `path` on machine `m`, from item `offset`. */
export async function listDir(m: MachineId, path: string, offset = 0): Promise<DirPage> {
  const res = await request(
    'GET',
    `/api/files/list?path=${encodeURIComponent(path)}&offset=${offset}`,
    undefined,
    timeoutOf(m),
    { machine: m },
  )
  return (await res.json()) as DirPage
}

/**
 * What each of `paths` is on machine `m`, in their order. Sent in as many requests as the core's
 * limits take, one after the other. `probe`: network paths count as missing without being
 * looked at. `quiet`: for reads in the background.
 */
export async function statPaths(
  m: MachineId,
  paths: string[],
  opts: { probe?: boolean; quiet?: boolean } = {},
): Promise<StatItem[]> {
  const extra = opts.probe === undefined ? {} : { probe: opts.probe }
  const empty = bytesOf(JSON.stringify({ paths: [], ...extra }))
  const batches: string[][] = []
  let batch: string[] = []
  let size = empty
  for (const path of paths) {
    // Its JSON, and the comma before it unless it comes first.
    const cost = bytesOf(JSON.stringify(path))
    if (batch.length > 0 && (batch.length === STAT_PATHS || size + 1 + cost > STAT_BYTES)) {
      batches.push(batch)
      batch = []
      size = empty
    }
    size += cost + (batch.length > 0 ? 1 : 0)
    batch.push(path)
  }
  if (batch.length > 0) batches.push(batch)
  const items: StatItem[] = []
  for (const b of batches) {
    const res = await request('POST', '/api/files/stat', { paths: b, ...extra }, timeoutOf(m), {
      machine: m,
      quiet: opts.quiet ?? false,
    })
    items.push(...((await res.json()) as { items: StatItem[] }).items)
  }
  return items
}

/** Up to 1 MiB of the file `path` on machine `m` from byte `offset`, as it is on disk. */
export async function readChunk(m: MachineId, path: string, offset: number): Promise<Chunk> {
  const res = await request(
    'GET',
    `/api/files/content?path=${encodeURIComponent(path)}&offset=${offset}`,
    undefined,
    SLOW_TIMEOUT_MS,
    { machine: m },
  )
  const bytes = new Uint8Array(await res.arrayBuffer())
  const chunk: Chunk = {
    bytes,
    size: Number(res.headers.get('X-File-Size')),
    mtime: Number(res.headers.get('X-File-Mtime')),
  }
  if (offset === 0) {
    if (chunk.size === 0) {
      chunk.kind = 'empty'
    } else {
      chunk.kind = res.headers.get('X-File-Kind') as 'text' | 'binary'
      const encoding = res.headers.get('X-File-Encoding')
      if (encoding) chunk.encoding = encoding
    }
  }
  return chunk
}

/** The address of the file `path` on machine `m` as it is, for an `<img>` or a new tab. */
export function rawUrl(m: MachineId, path: string): string {
  return machinePath(m, `/api/files/raw?path=${encodeURIComponent(path)}`)
}

/** The address that downloads `path` on machine `m` (a folder as a zip). */
export function downloadUrl(m: MachineId, path: string): string {
  return machinePath(m, `/api/files/download?path=${encodeURIComponent(path)}`)
}

/** A token to preview the html file `path` on machine `m`, from this machine's Hub. */
export async function viewToken(
  m: MachineId,
  path: string,
): Promise<{ token: string; url: string; expiresIn: number }> {
  const res = await request('POST', '/api/files/view-token', { machine: m, path })
  return (await res.json()) as { token: string; url: string; expiresIn: number }
}

/** Keeps a preview token alive; `VIEW_TOKEN_GONE` once it is not. */
export async function renewViewToken(token: string): Promise<void> {
  await request('POST', '/api/files/view-token/renew', { token })
}

/** The code a file tab's address holds for `path` on machine `m`. */
export async function encodeFileLink(m: MachineId, path: string): Promise<string> {
  const res = await request('POST', '/api/files/link', { machine: m, path })
  return ((await res.json()) as { code: string }).code
}

/** The machine and path of a file tab's code; `LINK_GONE` when it no longer works. */
export async function resolveFileLink(code: string): Promise<{ machine: MachineId; path: string }> {
  const res = await request('POST', '/api/files/link/resolve', { code })
  return (await res.json()) as { machine: MachineId; path: string }
}

/**
 * Whether machine `m`'s files can be read now: `offline` while it is not connected or its Hub's
 * API is not this one's (that has its own notice), `outdated` when its Hub has no file routes.
 */
export function filesSupport(m: MachineId): FilesSupport {
  if (m === 'local') return 'ok'
  const machine = machineOf(m)
  if (machine === null || machine.state !== 'connected') return 'offline'
  if (machine.compatible !== true) return 'offline'
  return machine.features?.includes('files') ? 'ok' : 'outdated'
}
