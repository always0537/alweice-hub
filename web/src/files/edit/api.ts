// The core's two routes for editing a text file (PRD-40, `GET` and `PUT /api/files/edit`), on any
// machine. Both are quiet: the page stays when the Hub cannot be reached (the editing state says
// so), and a failure of this machine's core keeps its reason.
import {
  ApiError,
  type MachineId,
  NoAnswer,
  putByXhr,
  request,
  Unreachable,
} from '../../api'
import { machineOf } from '../../machines'
import { texts } from '../../texts'
import { type FilesSupport, filesSupport, timeoutOf } from '../api'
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
/** The file is still the one of hash `known`: no text comes. */
export interface EditSame extends ReadAnswer {
  same: true
}
export interface EditText extends ReadAnswer {
  same?: undefined
  path: string
  encoding: string
  bom: boolean
  eol: Eol
  /** Every byte could be read in `encoding`. */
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
  /** The hash of what `changes` were made to; `null`: the file is gone and is made again. */
  base: string | null
  encoding: string
  eol: Eol
  changes: EditChange[]
  check: Check
  /** The only change holds the whole text. */
  full?: true
  convert?: 'utf-8'
  /** For a file made again. */
  bom?: boolean
}
export interface Saved {
  hash: string
  size: number
  mtime: number
}

/** The largest body sent with `fetch`, and the most bytes that may be on the way with
 *  `keepalive`: browsers refuse more than 64 KiB of them together. */
export const FETCH_BYTES = 60 * 1024
/** How long a large save may go without progress or an answer. */
export const IDLE_MS = 60_000

/** Whether files on machine `m` can be edited now: `outdated` also for a Hub that only reads. */
export function editSupport(m: MachineId): FilesSupport {
  const support = filesSupport(m)
  if (m === 'local' || support !== 'ok') return support
  return machineOf(m)?.features?.includes('files-edit') ? 'ok' : 'outdated'
}

/** The core's code for `error`; `null` when nothing answered. */
export const codeOf = (error: unknown) => (error instanceof ApiError ? error.code : null)

/** What failing to get an answer from machine `m` is, as `request` throws it. */
const noAnswer = (m: MachineId) =>
  m === 'local'
    ? new Unreachable()
    : new ApiError(0, 'MACHINE_UNREACHABLE', texts.machineUnreachable)

/**
 * The file `path` on machine `m` as text. `encoding`: only one the user picked, else the core
 * guesses. `known`: the hash the caller has. `editing`: it is being edited, so it may be larger
 * than a file that can be opened.
 */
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
    // The connection was cut while the text came.
    throw noAnswer(m)
  }
}

let keepaliveBytes = 0

/** Forgets the `keepalive` requests on the way (tests). */
export function resetKeepalive(): void {
  keepaliveBytes = 0
}

/**
 * Saves edits on machine `m`. The request goes out before this returns: a page that is going
 * away, or about to lock, has no later moment. `leaving`: with `keepalive`, when it and those
 * still on the way fit in what browsers take.
 */
export async function saveEdit(m: MachineId, body: SaveBody, leaving = false): Promise<Saved> {
  const text = JSON.stringify(body)
  const bytes = text.length > FETCH_BYTES ? Infinity : new TextEncoder().encode(text).length
  if (bytes > FETCH_BYTES) return saveLarge(m, text)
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

async function saveLarge(m: MachineId, text: string): Promise<Saved> {
  try {
    const { done } = putByXhr(m, '/api/files/edit', text, { idleMs: IDLE_MS, proxied: true })
    return (await done) as Saved
  } catch (e) {
    if (e instanceof NoAnswer) throw noAnswer(m)
    // An answer without the core's words: cut on its way, or not the core's.
    if (e instanceof ApiError && e.code === '' && (e.status < 300 || e.status >= 500)) {
      throw noAnswer(m)
    }
    throw e
  }
}
