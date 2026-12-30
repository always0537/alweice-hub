import { ApiError, type MachineId, request } from '../../api'
import { machineOf } from '../../machines'
import {
  FETCH_BYTES,
  type FilesSupport,
  filesSupport,
  noAnswer,
  putLarge,
  timeoutOf,
} from '../api'
import type { Check } from './check'

export type Eol = 'lf' | 'crlf'
type EditLock = 'hub' | 'trash' | null

interface ReadAnswer {
  hash: string
  size: number
  mtime: number
  writable: boolean
  lock: EditLock
}
export interface EditSame extends ReadAnswer {
  same: true
}
export interface EditText extends ReadAnswer {
  same?: undefined
  path: string
  encoding: string
  bom: boolean
  eol: Eol
  readable: boolean
  text: string
}

export interface EditChange {
  from: number
  to: number
  insert: string
}
export interface SaveBody {
  path: string
  base: string | null
  encoding: string
  eol: Eol
  changes: EditChange[]
  check: Check
  full?: true
  convert?: 'utf-8'
  bom?: boolean
}
export interface Saved {
  hash: string
  size: number
  mtime: number
}

export function editSupport(m: MachineId): FilesSupport {
  const support = filesSupport(m)
  if (m === 'local' || support !== 'ok') return support
  return machineOf(m)?.features?.includes('files-edit') ? 'ok' : 'outdated'
}

export const codeOf = (error: unknown) => (error instanceof ApiError ? error.code : null)

export async function readEdit(
  m: MachineId,
  path: string,
  opts: { encoding?: string; known?: string; editing?: boolean } = {},
): Promise<EditText | EditSame> {
  let query = `?path=${encodeURIComponent(path)}`
  if (opts.encoding !== undefined) query += `&encoding=${encodeURIComponent(opts.encoding)}`
  if (opts.known !== undefined) query += `&known=${encodeURIComponent(opts.known)}`
  if (opts.editing) query += '&editing=1'
  const res = await request('GET', `/api/files/edit${query}`, undefined, timeoutOf(m), {
    machine: m,
    quiet: true,
    apiErrors: true,
  })
  try {
    return (await res.json()) as EditText | EditSame
  } catch {
    throw noAnswer(m)
  }
}

let keepaliveBytes = 0

export function resetKeepalive(): void {
  keepaliveBytes = 0
}

/** The request goes out before this returns: a page going away has no later moment. */
export async function saveEdit(m: MachineId, body: SaveBody, leaving = false): Promise<Saved> {
  const text = JSON.stringify(body)
  const bytes = text.length > FETCH_BYTES ? Infinity : new TextEncoder().encode(text).length
  if (bytes > FETCH_BYTES) return (await putLarge(m, '/api/files/edit', text)) as Saved
  const keepalive = leaving && keepaliveBytes + bytes <= FETCH_BYTES
  if (keepalive) keepaliveBytes += bytes
  let res: Response
  try {
    res = await request('PUT', '/api/files/edit', text, timeoutOf(m), {
      machine: m,
      quiet: true,
      apiErrors: true,
      raw: true,
      keepalive,
    })
  } finally {
    if (keepalive) keepaliveBytes = Math.max(0, keepaliveBytes - bytes)
  }
  try {
    return (await res.json()) as Saved
  } catch {
    throw noAnswer(m)
  }
}
