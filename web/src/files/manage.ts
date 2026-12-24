// Changing files on any machine (PRD-38 I16): new folders, renames, deleting and the trash, the
// upload plan, downloading many items at once. Every call asks for the core's own errors
// (`apiErrors`), so a failed rename or a full disk on this machine shows its reason rather than
// "Can't reach". Lists longer than one body may carry go in batches, one after the other.
import {
  Aborted,
  ApiError,
  type MachineId,
  machinePath,
  NoAnswer,
  putByXhr,
  request,
  Unreachable,
} from '../api'
import { onScopeDispose, watch } from 'vue'
import { onAgentEvent } from '../events'
import { session } from '../session'
import { retargetFiles } from '../workspace/tabs'
import { machineOf } from '../machines'
import { texts } from '../texts'
import { BATCH_BYTES, batchBy, bodyBytes, filesSupport, timeoutOf } from './api'
import { askConflicts } from './conflicts'
import { notify } from './notice'
import { retargetRoots } from './panes'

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
/** An upload stopped by its `abort`. */
export class UploadAborted extends Error {}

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

async function call(
  m: MachineId,
  method: string,
  path: string,
  body?: unknown,
  noTimeout = false,
): Promise<Response> {
  return request(method, path, body, timeoutOf(m), {
    machine: m,
    apiErrors: true,
    noTimeout,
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
 * the batches after it are still sent. `forever` waits as long as it takes: the core deletes
 * everything in a folder before it answers.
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
      const res = await call(
        m,
        'POST',
        '/api/files/delete',
        { paths: batch, forever },
        forever,
      )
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

const lastName = (rel: string) =>
  rel
    .split(/[\\/]/)
    .filter((n) => n !== '')
    .at(-1) ?? rel

/**
 * Restores the trash items `ids` of machine `m`, asking about the names they would take, and
 * shows how it went (`nameOf` names an item). Closing the question calls it all off; nothing
 * restored (everything skipped) shows nothing.
 */
export async function restoreAsking(
  m: MachineId,
  ids: string[],
  nameOf: (id: string) => string,
): Promise<void> {
  let result: RestoreResult
  try {
    result = await restore(m, ids)
    if ('conflicts' in result) {
      const answers = await askConflicts(
        result.conflicts.map((c) => ({
          key: c.rel === '' ? c.id : `${c.id}/${c.rel}`,
          name: c.rel === '' ? nameOf(c.id) : lastName(c.rel),
          existing: c.existing,
          incoming: c.incoming,
        })),
      )
      if (answers === null) return
      result = await restore(m, ids, answers)
    }
  } catch (e) {
    const error = itemErrorOf(e)
    if (error === null) throw e
    notify({ action: 'Restored', items: ids.map((id) => ({ name: nameOf(id), error })) })
    return
  }
  if (!('items' in result) || result.items.length === 0) return
  notify({
    action: 'Restored',
    items: result.items.map((i) =>
      'error' in i ? { name: nameOf(i.id), error: i.error } : { name: nameOf(i.id) },
    ),
  })
}

export async function deleteForever(m: MachineId, ids: string[]): Promise<void> {
  await call(m, 'POST', '/api/files/trash/delete', { ids })
}

/**
 * Deletes the trash items `ids` of machine `m`, in batches; the ids whose batch failed, which are
 * still in the trash.
 */
export async function deleteTrashed(m: MachineId, ids: string[]): Promise<Set<string>> {
  const kept = new Set<string>()
  for (const batch of batchBy(ids, MAX_ITEMS, BATCH_BYTES, bodyBytes({ ids: [] }))) {
    try {
      await deleteForever(m, batch)
    } catch (e) {
      if (itemErrorOf(e) === null) throw e
      for (const id of batch) kept.add(id)
    }
  }
  return kept
}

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

/**
 * Uploads `file` to `path` on machine `m` in one streamed request; `file` `null` makes the empty
 * folder `path`. An XMLHttpRequest rather than `request`: fetch reports no upload progress.
 * `conflict` says what to do should an item named so appear after the plan was made. `done`
 * gives where it went (and the folder it went in, when that folder took another name); an error
 * answer is an ApiError (a locked page or a lost sign-in are dealt with as `request` does), the
 * connection failing is `UPLOAD_STOPPED`, `abort` is `UploadAborted`.
 */
export function uploadFile(
  m: MachineId,
  path: string,
  file: File | null,
  conflict: 'replace' | 'keep' | 'fail',
  onProgress: (loaded: number) => void,
): { done: Promise<{ path: string; dirRenamed?: { from: string; to: string } }>; abort(): void } {
  let query = `?path=${encodeURIComponent(path)}&conflict=${conflict}`
  if (file === null) query += '&dir=1'
  const { done, abort } = putByXhr(m, `/api/files/upload${query}`, file, { onProgress })
  const went = done.then(
    (answer) => answer as { path: string; dirRenamed?: { from: string; to: string } },
    (e: unknown) => {
      if (e instanceof Aborted) throw new UploadAborted()
      if (e instanceof NoAnswer) throw new ApiError(0, 'UPLOAD_STOPPED', texts.uploadStopped)
      throw e
    },
  )
  return { done: went, abort }
}

/** Calls `cb` whenever machine `m`'s trash changes; returns how to stop. */
export function onTrashChanged(m: MachineId, cb: () => void): () => void {
  return onAgentEvent((e) => {
    if (e.machine === m && e.type === 'files.trash') cb()
  })
}

/** The channel the Hub windows of this browser tell one another of paths that changed on. */
export const RETARGET_CHANNEL = 'alweice-hub-retarget'

interface Retarget {
  machine: MachineId
  from: string
  to: string
}

let channel: BroadcastChannel | null = null

/** Moves this window's tabs and panel places from `from` to `to` on machine `m`. */
async function retargetHere(m: MachineId, from: string, to: string): Promise<void> {
  await retargetFiles(m, from, to)
  retargetRoots(m, from, to)
}

/**
 * After `from` on machine `m` was renamed or moved to `to` from this window: its tabs and panel
 * places follow, here and in the other Hub windows of this browser. Not for a change heard of
 * (an event, another window): only the window that made it tells the others.
 */
export async function retargetPath(m: MachineId, from: string, to: string): Promise<void> {
  await retargetHere(m, from, to)
  const message: Retarget = { machine: m, from, to }
  try {
    channel?.postMessage(message)
  } catch {
    // Closed meanwhile (signed out): the other windows have nothing to follow either.
  }
}

function heard(e: MessageEvent) {
  const d = e.data as Partial<Retarget> | null
  if (typeof d?.machine !== 'string' || typeof d.from !== 'string' || typeof d.to !== 'string') {
    return
  }
  void retargetHere(d.machine, d.from, d.to)
}

/**
 * Listens to the other windows while signed in. App calls it in its setup; a browser without
 * BroadcastChannel only follows its own changes.
 */
export function startRetarget(): void {
  const close = () => {
    channel?.close()
    channel = null
  }
  watch(
    () => session.signedIn,
    (signedIn) => {
      close()
      if (!signedIn || typeof BroadcastChannel !== 'function') return
      channel = new BroadcastChannel(RETARGET_CHANNEL)
      channel.onmessage = heard
    },
    { immediate: true },
  )
  onScopeDispose(close)
}
