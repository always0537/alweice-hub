// Changing files on any machine (PRD-38 I16): new folders, renames, deleting and the trash, the
// upload plan, downloading many items at once. Every call asks for the core's own errors
// (`apiErrors`), so a failed rename or a full disk on this machine shows its reason rather than
// "Can't reach". Lists longer than one body may carry go in batches, one after the other.
import { ApiError, type MachineId, machinePath, request, Unreachable } from '../api'
import { machineOf } from '../machines'
import { texts } from '../texts'
import { BATCH_BYTES, batchBy, bodyBytes, filesSupport, timeoutOf } from './api'

export type { Lock } from './api'

export interface ItemError {
  code: string
  message: string
}
export type ItemResult = { path: string; trashId?: string; error?: ItemError }
export interface TrashItem {
  id: string
  name: string
  original: string
  kind: 'file' | 'dir'
  size: number | null
  at: number
  reason: 'deleted' | 'replaced'
}
export interface Conflict {
  rel: string
  existing: 'file' | 'dir'
  incoming: 'file' | 'dir'
}
export type RestoreResult =
  | { conflicts: (Conflict & { id: string })[] }
  | {
      items: ({ id: string; path: string; partial?: true } | { id: string; error: ItemError })[]
    }
export type Answer = 'replace' | 'keep' | 'skip'
export type Answers = Record<string, Answer>
export interface UploadItem {
  rel: string
  kind: 'file' | 'dir'
  size: number
}
export interface UploadPlan {
  items: { rel: string; target: string; renamed: boolean }[]
  conflicts: Conflict[]
}

/** The most items the core takes in one delete or download request, and in one download. */
const MAX_ITEMS = 1000
/** The most items the core takes in one upload plan request. */
const MAX_PLAN_ITEMS = 5000

/**
 * Whether machine `m`'s files can be changed now: as `filesSupport` says, and `outdated` for a
 * Hub that can read files but not change them.
 */
export function filesManage(m: MachineId): 'ok' | 'offline' | 'outdated' {
  if (m === 'local') return 'ok'
  const support = filesSupport(m)
  if (support !== 'ok') return support
  return machineOf(m)?.features?.includes('files-manage') ? 'ok' : 'outdated'
}

async function call(m: MachineId, method: string, path: string, body?: unknown): Promise<Response> {
  return request(method, path, body, timeoutOf(m), {
    machine: m,
    apiErrors: true,
  })
}

/** Makes the folder `name` in `dir` on machine `m`; its path. */
export async function mkdir(m: MachineId, dir: string, name: string): Promise<string> {
  const res = await call(m, 'POST', '/api/files/mkdir', { path: dir, name })
  return ((await res.json()) as { path: string }).path
}

/** Renames `path` on machine `m` to `name`; its new path. */
export async function rename(m: MachineId, path: string, name: string): Promise<string> {
  const res = await call(m, 'POST', '/api/files/rename', { path, name })
  return ((await res.json()) as { path: string }).path
}

const itemErrorOf = (e: unknown): ItemError | null => {
  if (e instanceof ApiError) return { code: e.code, message: e.message }
  if (e instanceof Unreachable) return { code: 'UNREACHABLE', message: texts.cantReachShort }
  return null
}

/**
 * Deletes `paths` on machine `m` (into its trash unless `forever`); what became of each, in their
 * order. A batch that fails as a whole counts each of its items as failed with that error, and
 * the batches after it are still sent.
 */
export async function deletePaths(
  m: MachineId,
  paths: string[],
  forever = false,
): Promise<ItemResult[]> {
  const results: ItemResult[] = []
  const empty = bodyBytes({ paths: [], forever })
  for (const batch of batchBy(paths, MAX_ITEMS, BATCH_BYTES, empty)) {
    try {
      const res = await call(m, 'POST', '/api/files/delete', {
        paths: batch,
        forever,
      })
      results.push(...((await res.json()) as { items: ItemResult[] }).items)
    } catch (e) {
      const error = itemErrorOf(e)
      if (error === null) throw e
      results.push(...batch.map((path) => ({ path, error })))
    }
  }
  return results
}

/** What is in machine `m`'s trash, newest first. */
export async function listTrash(m: MachineId): Promise<TrashItem[]> {
  const res = await call(m, 'GET', '/api/files/trash')
  return ((await res.json()) as { items: TrashItem[] }).items
}

/**
 * Puts the trash items `ids` back on machine `m`. Without `answers`, conflicts come back to be
 * asked about; with them, what became of each item (items skipped as a whole are not listed).
 */
export async function restore(
  m: MachineId,
  ids: string[],
  answers?: Answers,
): Promise<RestoreResult> {
  const body = answers === undefined ? { ids } : { ids, answers }
  const res = await call(m, 'POST', '/api/files/trash/restore', body)
  return (await res.json()) as RestoreResult
}

/** Deletes the trash items `ids` of machine `m` for good. */
export async function deleteForever(m: MachineId, ids: string[]): Promise<void> {
  await call(m, 'POST', '/api/files/trash/delete', { ids })
}

/** Deletes everything in machine `m`'s trash for good. */
export async function emptyTrash(m: MachineId): Promise<void> {
  await call(m, 'POST', '/api/files/trash/empty', {})
}

/**
 * Where each of `items` would be uploaded into `dest` on machine `m`, and which take a name
 * already there. Any batch failing fails the whole plan: nothing is to be uploaded then.
 */
export async function planUpload(
  m: MachineId,
  dest: string,
  items: UploadItem[],
): Promise<UploadPlan> {
  const plan: UploadPlan = { items: [], conflicts: [] }
  const empty = bodyBytes({ dest, items: [] })
  for (const batch of batchBy(items, MAX_PLAN_ITEMS, BATCH_BYTES, empty)) {
    const res = await call(m, 'POST', '/api/files/upload/plan', {
      dest,
      items: batch,
    })
    const part = (await res.json()) as UploadPlan
    plan.items.push(...part.items)
    plan.conflicts.push(...part.conflicts)
  }
  return plan
}

/** A download code holding every one of `paths` on machine `m`, added in batches. */
async function batchCode(m: MachineId, paths: string[]): Promise<string> {
  const [first, ...more] = batchBy(paths, MAX_ITEMS, BATCH_BYTES, bodyBytes({ paths: [] }))
  const res = await call(m, 'POST', '/api/files/download/batch', {
    paths: first ?? [],
  })
  const { code } = (await res.json()) as { code: string }
  const rest = more.flat()
  const empty = bodyBytes({ code, paths: [] })
  for (const batch of batchBy(rest, MAX_ITEMS, BATCH_BYTES, empty)) {
    await call(m, 'POST', '/api/files/download/batch', { code, paths: batch })
  }
  return code
}

/**
 * Downloads `paths` on machine `m` as one zip. The paths go in request bodies only: the address
 * the browser opens holds just a code. A code that expired between batches is asked for once
 * more from the start.
 */
export async function downloadMany(m: MachineId, paths: string[]): Promise<void> {
  if (paths.length > MAX_ITEMS) {
    throw new ApiError(0, 'TOO_MANY', texts.downloadTooMany(MAX_ITEMS))
  }
  let code: string
  try {
    code = await batchCode(m, paths)
  } catch (e) {
    if (!(e instanceof ApiError && e.code === 'BATCH_GONE')) throw e
    code = await batchCode(m, paths)
  }
  const a = document.createElement('a')
  a.href = machinePath(m, `/api/files/download?batch=${encodeURIComponent(code)}`)
  a.download = ''
  a.style.display = 'none'
  document.body.append(a)
  a.click()
  a.remove()
}
