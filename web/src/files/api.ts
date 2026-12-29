// The core's file routes (PRD-37) for any machine: reading folders and files, the addresses of
// raw files and downloads, and the links of file tabs. Errors come as `request` throws them; an
// older remote Hub without these routes answers `NOT_FOUND`, which the caller reads.
import {
  ApiError,
  type MachineId,
  machinePath,
  NoAnswer,
  putByXhr,
  request,
  SLOW_TIMEOUT_MS,
  TIMEOUT_MS,
  Unreachable,
} from '../api'
import { machineOf } from '../machines'
import { texts } from '../texts'

/**
 * Why the Hub will not change an item (PRD-38): its own data folder, its trash, or a root. An
 * older remote Hub says nothing of it, so the fields that carry it are optional.
 */
export type Lock = 'hub' | 'trash' | 'root'

export interface DirEntry {
  name: string
  kind: 'dir' | 'file'
  hidden: boolean
  lock?: Lock | null
  /** A folder only: whether items can be put in it. */
  inside?: boolean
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
  /** `inside`: nothing in this folder may be changed. */
  lock?: 'inside' | null
  selfLock?: Lock | null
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

/** The most paths one stat request may carry. */
const STAT_PATHS = 200
/** The body bytes one request of a list may carry: the core refuses more than 64 KiB. */
export const BATCH_BYTES = 49152

/** Another machine answers through its forward, which can take longer. */
export const timeoutOf = (m: MachineId) => (m === 'local' ? TIMEOUT_MS : SLOW_TIMEOUT_MS)

export const bytesOf = (text: string) => new TextEncoder().encode(text).length

/** The size of `body` as JSON, to give `batchBy` as `emptyBodyBytes`. */
export const bodyBytes = (body: unknown) => bytesOf(JSON.stringify(body))

/**
 * `items` cut, in their order, into lists of at most `max` items whose JSON array fits a body of
 * `bytesBudget` bytes, `emptyBodyBytes` being the body's size with the array empty. An item too
 * big for the budget on its own still goes, alone (the core then says what is wrong).
 */
export function batchBy<T>(
  items: T[],
  max: number,
  bytesBudget = BATCH_BYTES,
  emptyBodyBytes = 0,
): T[][] {
  const batches: T[][] = []
  let batch: T[] = []
  let size = emptyBodyBytes
  for (const item of items) {
    // Its JSON, and the comma before it unless it comes first.
    const cost = bytesOf(JSON.stringify(item))
    if (batch.length > 0 && (batch.length === max || size + 1 + cost > bytesBudget)) {
      batches.push(batch)
      batch = []
      size = emptyBodyBytes
    }
    size += cost + (batch.length > 0 ? 1 : 0)
    batch.push(item)
  }
  if (batch.length > 0) batches.push(batch)
  return batches
}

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
  const empty = bodyBytes({ paths: [], ...extra })
  const items: StatItem[] = []
  for (const b of batchBy(paths, STAT_PATHS, BATCH_BYTES, empty)) {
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

const rawPath = (path: string) => `/api/files/raw?path=${encodeURIComponent(path)}`

/** The address of the file `path` on machine `m` as it is, for an `<img>` or a new tab. */
export function rawUrl(m: MachineId, path: string): string {
  return machinePath(m, rawPath(path))
}

/** The whole file `path` on machine `m` as it is. */
export async function readRaw(m: MachineId, path: string): Promise<Blob> {
  const opts = { machine: m, quiet: true, apiErrors: true }
  return (await request('GET', rawPath(path), undefined, SLOW_TIMEOUT_MS, opts)).blob()
}

/** The address that downloads `path` on machine `m` (a folder as a zip). */
export function downloadUrl(m: MachineId, path: string): string {
  return machinePath(m, `/api/files/download?path=${encodeURIComponent(path)}`)
}

/** The largest text sent with `fetch`, and the most bytes that may be on the way with
 *  `keepalive`: browsers refuse more than 64 KiB of them together. */
export const FETCH_BYTES = 60 * 1024
/** How long a larger one may go without progress or an answer. */
export const IDLE_MS = 60_000

/** What failing to get an answer from machine `m` is, as `request` throws it. */
export const noAnswer = (m: MachineId) =>
  m === 'local'
    ? new Unreachable()
    : new ApiError(0, 'MACHINE_UNREACHABLE', texts.machineUnreachable)

/** PUTs `body`, too large for `fetch`, to `path` of machine `m`; fails as a quiet `request`. */
export async function putLarge(
  m: MachineId,
  path: string,
  body: Blob | string,
): Promise<unknown> {
  try {
    return await putByXhr(m, path, body, { idleMs: IDLE_MS, proxied: true }).done
  } catch (e) {
    if (e instanceof NoAnswer) throw noAnswer(m)
    // An answer without the core's words: cut on its way, or not the core's.
    if (e instanceof ApiError && e.code === '' && (e.status < 300 || e.status >= 500)) {
      throw noAnswer(m)
    }
    throw e
  }
}

/** A token to preview the html file `path` on machine `m`, from this machine's Hub. */
export async function viewToken(
  m: MachineId,
  path: string,
  quiet = false,
): Promise<{ token: string; url: string; expiresIn: number }> {
  const body = { machine: m, path }
  const res = await request('POST', '/api/files/view-token', body, TIMEOUT_MS, { quiet })
  return (await res.json()) as { token: string; url: string; expiresIn: number }
}

/** Keeps a preview token alive; `VIEW_TOKEN_GONE` once it is not. */
export async function renewViewToken(token: string, quiet = false): Promise<void> {
  await request('POST', '/api/files/view-token/renew', { token }, TIMEOUT_MS, { quiet })
}

/**
 * Makes `text` what a preview token shows for its html file, in place of what is on the disk;
 * `VIEW_TOKEN_GONE` once there is no such token. Quiet. Whatever the file's machine, the token,
 * and so this, is this machine's Hub's.
 */
export async function putViewText(token: string, text: string): Promise<void> {
  const path = `/api/files/view-text?token=${encodeURIComponent(token)}`
  if (text.length > FETCH_BYTES || bytesOf(text) > FETCH_BYTES) {
    await putLarge('local', path, text)
    return
  }
  await request('PUT', path, text, TIMEOUT_MS, { quiet: true, apiErrors: true, raw: true })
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
