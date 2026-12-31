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
import type { DiffGroup } from '../workspace/tabs'

export type Lock = 'hub' | 'trash' | 'root'

export interface DirEntry {
  name: string
  kind: 'dir' | 'file'
  hidden: boolean
  lock?: Lock | null
  inside?: boolean
}

export interface DirPage {
  path: string
  parent: string | null
  roots: string[]
  total: number
  offset: number
  entries: DirEntry[]
  mtime: number
  lock?: 'inside' | null
  selfLock?: Lock | null
}

export interface StatItem {
  path: string
  kind: 'file' | 'dir' | 'missing'
  size?: number
  mtime?: number
}

export interface Chunk {
  bytes: Uint8Array
  size: number
  mtime: number
  kind?: 'text' | 'binary' | 'empty'
  encoding?: string
}

export type FilesSupport = 'ok' | 'offline' | 'outdated'

const STAT_PATHS = 200
export const BATCH_BYTES = 49152

export const timeoutOf = (m: MachineId) => (m === 'local' ? TIMEOUT_MS : SLOW_TIMEOUT_MS)

export const bytesOf = (text: string) => new TextEncoder().encode(text).length

export const bodyBytes = (body: unknown) => bytesOf(JSON.stringify(body))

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

export function rawUrl(m: MachineId, path: string): string {
  return machinePath(m, rawPath(path))
}

export async function readRaw(m: MachineId, path: string): Promise<Blob> {
  const opts = { machine: m, quiet: true, apiErrors: true }
  return (await request('GET', rawPath(path), undefined, SLOW_TIMEOUT_MS, opts)).blob()
}

export function downloadUrl(m: MachineId, path: string): string {
  return machinePath(m, `/api/files/download?path=${encodeURIComponent(path)}`)
}

/** Browsers refuse more than 64 KiB of `keepalive` bodies on their way together. */
export const FETCH_BYTES = 60 * 1024
export const IDLE_MS = 60_000

export const noAnswer = (m: MachineId) =>
  m === 'local'
    ? new Unreachable()
    : new ApiError(0, 'MACHINE_UNREACHABLE', texts.machineUnreachable)

export async function putLarge(
  m: MachineId,
  path: string,
  body: Blob | string,
): Promise<unknown> {
  try {
    return await putByXhr(m, path, body, { idleMs: IDLE_MS, proxied: true }).done
  } catch (e) {
    if (e instanceof NoAnswer) throw noAnswer(m)
    if (e instanceof ApiError && e.code === '' && (e.status < 300 || e.status >= 500)) {
      throw noAnswer(m)
    }
    throw e
  }
}

export async function viewToken(
  m: MachineId,
  path: string,
  quiet = false,
): Promise<{ token: string; url: string; expiresIn: number }> {
  const body = { machine: m, path }
  const res = await request('POST', '/api/files/view-token', body, TIMEOUT_MS, { quiet })
  return (await res.json()) as { token: string; url: string; expiresIn: number }
}

export async function renewViewToken(token: string, quiet = false): Promise<void> {
  await request('POST', '/api/files/view-token/renew', { token }, TIMEOUT_MS, { quiet })
}

export async function putViewText(token: string, text: string): Promise<void> {
  const path = `/api/files/view-text?token=${encodeURIComponent(token)}`
  if (text.length > FETCH_BYTES || bytesOf(text) > FETCH_BYTES) {
    await putLarge('local', path, text)
    return
  }
  await request('PUT', path, text, TIMEOUT_MS, { quiet: true, apiErrors: true, raw: true })
}

export type LinkedDiff = { root: string; group: DiffGroup; from: string | null }
export type FileLink = { machine: MachineId; path: string; diff?: LinkedDiff }

export async function encodeFileLink(
  m: MachineId,
  path: string,
  diff?: LinkedDiff,
): Promise<string> {
  const res = await request('POST', '/api/files/link', { machine: m, path, diff })
  return ((await res.json()) as { code: string }).code
}

export async function resolveFileLink(code: string): Promise<FileLink> {
  const res = await request('POST', '/api/files/link/resolve', { code })
  return (await res.json()) as FileLink
}

export function filesSupport(m: MachineId): FilesSupport {
  if (m === 'local') return 'ok'
  const machine = machineOf(m)
  if (machine === null || machine.state !== 'connected') return 'offline'
  if (machine.compatible !== true) return 'offline'
  return machine.features?.includes('files') ? 'ok' : 'outdated'
}
