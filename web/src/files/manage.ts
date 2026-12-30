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
export class UploadAborted extends Error {}

export interface UploadPlan {
  items: { rel: string; target: string; renamed: boolean }[]
  conflicts: Conflict[]
}

const MAX_ITEMS = 1000
const MAX_PLAN_ITEMS = 5000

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

export async function mkdir(m: MachineId, dir: string, name: string): Promise<string> {
  const res = await call(m, 'POST', '/api/files/mkdir', { path: dir, name })
  return ((await res.json()) as { path: string }).path
}

export async function rename(m: MachineId, path: string, name: string): Promise<string> {
  const res = await call(m, 'POST', '/api/files/rename', { path, name })
  return ((await res.json()) as { path: string }).path
}

const itemErrorOf = (e: unknown): ItemError | null => {
  if (e instanceof ApiError) return { code: e.code, message: e.message }
  if (e instanceof Unreachable) return { code: 'UNREACHABLE', message: texts.cantReachShort }
  return null
}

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

export async function listTrash(m: MachineId): Promise<TrashItem[]> {
  const res = await call(m, 'GET', '/api/files/trash')
  return ((await res.json()) as { items: TrashItem[] }).items
}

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

/** The paths go in request bodies only, never in an address. */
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

/** An XMLHttpRequest: `fetch` reports no upload progress. */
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

export function onTrashChanged(m: MachineId, cb: () => void): () => void {
  return onAgentEvent((e) => {
    if (e.machine === m && e.type === 'files.trash') cb()
  })
}

export const RETARGET_CHANNEL = 'alweice-hub-retarget'

interface Retarget {
  machine: MachineId
  from: string
  to: string
}

let channel: BroadcastChannel | null = null

async function retargetHere(m: MachineId, from: string, to: string): Promise<void> {
  await retargetFiles(m, from, to)
  retargetRoots(m, from, to)
}

export async function retargetPath(m: MachineId, from: string, to: string): Promise<void> {
  await retargetHere(m, from, to)
  const message: Retarget = { machine: m, from, to }
  try {
    channel?.postMessage(message)
  } catch {
  }
}

function heard(e: MessageEvent) {
  const d = e.data as Partial<Retarget> | null
  if (typeof d?.machine !== 'string' || typeof d.from !== 'string' || typeof d.to !== 'string') {
    return
  }
  void retargetHere(d.machine, d.from, d.to)
}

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
