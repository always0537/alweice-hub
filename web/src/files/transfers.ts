import { computed, effectScope, ref, type Ref, watch } from 'vue'
import { ApiError, LONG_TIMEOUT_MS, type MachineId, request } from '../api'
import { onAgentEvent, onResync } from '../events'
import { lockState } from '../lock'
import { machineOf } from '../machines'
import { baseName } from '../paths'
import { session } from '../session'
import { texts } from '../texts'
import { showToast } from '../toast'
import { BATCH_BYTES, batchBy, bodyBytes } from './api'
import { askConflicts } from './conflicts'
import { type Answers, type Conflict, filesManage } from './manage'
import { outermost } from './panel'
import { askNoTrash, type NoTrashAnswer } from './transferAsk'
import { confirmWorkFolders } from './treeActions'

export type TransferState =
  | 'queued'
  | 'running'
  | 'waiting'
  | 'done'
  | 'partial'
  | 'failed'
  | 'cancelled'

export interface Transfer {
  id: string
  op: 'copy' | 'move'
  from: MachineId
  to: MachineId
  dest: string
  name: string
  count: number
  state: TransferState
  wait: {
    machine: MachineId
    why: 'offline' | 'updating' | 'incompatible' | 'link'
    need?: string | null
  } | null
  files: number
  doneFiles: number
  bytes: number
  doneBytes: number
  speed: number | null
  eta: number | null
  failed: number
  at: number
  ended: number | null
}

export interface TransferResult {
  rel: string
  error?: { code: string; message: string }
  savedAs?: string
}

export type TransfersStatus = 'loading' | 'ready' | 'error'

const list = ref<Transfer[]>([])
const status = ref<TransfersStatus>('loading')
let heard: { put: Map<string, Transfer>; cleared: Set<string> } | null = null
let reads = 0
let stopListening: (() => void) | null = null
// Detached: a watch made while a component is set up would stop with that component.
const detached = effectScope(true)
const unfinished = detached.run(() =>
  computed(() => list.value.filter((t) => isUnfinished(t)).length),
)!

const usable = () => session.phase === 'ready' && session.signedIn && !lockState.locked

export const isUnfinished = (t: Transfer) =>
  t.state === 'queued' || t.state === 'running' || t.state === 'waiting'

function put(t: Transfer) {
  const at = list.value.findIndex((x) => x.id === t.id)
  if (at === -1) list.value = [t, ...list.value]
  else list.value = list.value.map((x, i) => (i === at ? t : x))
}

function drop(ids: string[]) {
  const gone = new Set(ids)
  list.value = list.value.filter((t) => !gone.has(t.id))
}

async function read() {
  if (!usable()) return
  const mine = ++reads
  heard = { put: new Map(), cleared: new Set() }
  if (status.value === 'error') status.value = 'loading'
  let got: Transfer[]
  try {
    const res = await request('GET', '/api/transfers', undefined, undefined, {
      apiErrors: true,
      quiet: true,
    })
    got = ((await res.json()) as { transfers: Transfer[] }).transfers
  } catch {
    if (reads === mine) {
      heard = null
      status.value = 'error'
    }
    return
  }
  if (reads !== mine) return
  const meanwhile = heard
  heard = null
  const kept = got
    .filter((t) => !meanwhile.cleared.has(t.id))
    .map((t) => meanwhile.put.get(t.id) ?? t)
  const fresh = [...meanwhile.put.values()].filter((t) => !kept.some((k) => k.id === t.id))
  list.value = [...fresh.reverse(), ...kept]
  status.value = 'ready'
}

function empty() {
  reads++
  heard = null
  list.value = []
  status.value = 'loading'
}

function listen() {
  const stops = [
    onAgentEvent((e) => {
      if (e.type !== 'transfers.changed' || e.machine !== 'local') return
      const data = e.data as { transfer?: Transfer; cleared?: string[] } | null
      const t = data?.transfer
      if (t && typeof t.id === 'string') {
        heard?.put.set(t.id, t)
        put(t)
      }
      const cleared = data?.cleared
      if (Array.isArray(cleared)) {
        for (const id of cleared) {
          heard?.put.delete(id)
          heard?.cleared.add(id)
        }
        drop(cleared)
      }
    }),
    onResync(() => void read()),
    detached.run(() =>
      watch(usable, (now) => {
        if (!now) empty()
        else void read()
      }),
    )!,
  ]
  stopListening = () => {
    for (const stop of stops) stop()
  }
}

export function transfers(): Ref<Transfer[]> {
  if (!stopListening) {
    listen()
    void read()
  }
  return list
}

export function transfersStatus(): Ref<TransfersStatus> {
  transfers()
  return status
}

export function reloadTransfers(): Promise<void> {
  if (!stopListening) listen()
  return read()
}

export function unfinishedCount(): Ref<number> {
  transfers()
  return unfinished
}

export function unfinishedOn(m: MachineId): number {
  return transfers().value.filter(
    (t) => isUnfinished(t) && (m === 'local' || t.from === m || t.to === m),
  ).length
}

const transferPath = (id: string, what: string) =>
  `/api/transfers/${encodeURIComponent(id)}/${what}`

async function onTransfer(method: string, path: string, timeoutMs?: number): Promise<Response> {
  try {
    return await request(method, path, undefined, timeoutMs, { apiErrors: true })
  } catch (e) {
    if (e instanceof ApiError && e.code === 'TRANSFER_NOT_FOUND') await read()
    throw e
  }
}

export async function cancelTransfer(id: string): Promise<void> {
  const res = await onTransfer('POST', transferPath(id, 'cancel'), LONG_TIMEOUT_MS)
  put(((await res.json()) as { transfer: Transfer }).transfer)
}

export async function clearFinished(): Promise<void> {
  const res = await request('POST', '/api/transfers/clear', undefined, undefined, {
    apiErrors: true,
  })
  drop(((await res.json()) as { cleared: string[] }).cleared)
}

export async function results(id: string): Promise<TransferResult[]> {
  const res = await onTransfer('GET', transferPath(id, 'results'))
  return ((await res.json()) as { items: TransferResult[] }).items
}

export const transferPlanning = ref(false)
let planning = 0

const MAX_PATHS = 1000
const PLAN_ID = 'x'.repeat(26)
const REFUSED = ['MACHINE_UNAVAILABLE', 'MACHINE_OUTDATED', 'MACHINE_INCOMPATIBLE']

interface Plan {
  plan: string
  conflicts: Conflict[]
  noTrash?: string[]
}

export const nameOf = (m: MachineId) =>
  m === 'local' ? texts.localMachine : (machineOf(m)?.name ?? m)

export const noTransferText = (m: MachineId, why: 'offline' | 'outdated') =>
  why === 'offline'
    ? texts.filesOffline(nameOf(m))
    : texts.transferOutdated(nameOf(m), machineOf(m)?.remoteVersion ?? texts.versionUnknown)

function sayRefused(e: ApiError, from: MachineId, to: MachineId) {
  const words = e.message.split(/\s+/)
  const m = words.includes(to) ? to : words.includes(from) ? from : to
  showToast(noTransferText(m, e.code === 'MACHINE_OUTDATED' ? 'outdated' : 'offline'))
}

const refused = (e: unknown): e is ApiError =>
  e instanceof ApiError && e.status === 409 && REFUSED.includes(e.code)

async function planBatch(body: unknown): Promise<Plan> {
  const res = await request('POST', '/api/transfers/plan', body, undefined, {
    apiErrors: true,
    noTimeout: true,
  })
  return (await res.json()) as Plan
}

async function makePlan(
  op: 'copy' | 'move',
  from: MachineId,
  paths: string[],
  to: MachineId,
  dest: string,
): Promise<Plan> {
  const empty = bodyBytes({ op, from, to, dest, paths: [], final: false, plan: PLAN_ID })
  const batches = batchBy(paths, MAX_PATHS, BATCH_BYTES, empty)
  planning++
  transferPlanning.value = true
  try {
    let plan: string | null = null
    let got: Plan | null = null
    for (const [i, batch] of batches.entries()) {
      const final = i === batches.length - 1
      got = await planBatch(
        plan === null
          ? { op, from, to, dest, paths: batch, final }
          : { plan, paths: batch, final },
      )
      plan = got.plan
    }
    return got!
  } finally {
    planning = Math.max(0, planning - 1)
    transferPlanning.value = planning > 0
  }
}

export async function planAndStart(
  op: 'copy' | 'move',
  from: MachineId,
  chosen: string[],
  to: MachineId,
  dest: string,
): Promise<boolean> {
  const paths = outermost(from, chosen)
  if (paths.length === 0) return false
  if (paths.length > MAX_PATHS) {
    throw new ApiError(0, 'TOO_MANY', texts.pasteTooMany(MAX_PATHS))
  }
  if (op === 'move' && !(await confirmWorkFolders(from, paths))) return false
  for (let tries = 1; ; tries++) {
    let plan: Plan
    try {
      plan = await makePlan(op, from, paths, to, dest)
    } catch (e) {
      if (!refused(e)) throw e
      sayRefused(e, from, to)
      return false
    }
    const answers = await askConflicts(
      plan.conflicts.map((c) => ({
        key: c.rel,
        name: baseName(c.rel),
        existing: c.existing,
        incoming: c.incoming,
      })),
    )
    if (answers === null) return false
    const body: { plan: string; answers: Answers; noTrash?: NoTrashAnswer } = {
      plan: plan.plan,
      answers,
    }
    if (op === 'move' && (plan.noTrash?.length ?? 0) > 0) {
      const noTrash = await askNoTrash(nameOf(from), plan.noTrash!)
      if (noTrash === null) return false
      body.noTrash = noTrash
    }
    let res: Response
    try {
      res = await request('POST', '/api/transfers', body, undefined, { apiErrors: true })
    } catch (e) {
      if (e instanceof ApiError && e.code === 'PLAN_GONE' && tries === 1) continue
      if (!refused(e)) throw e
      sayRefused(e, from, to)
      return false
    }
    const started = ((await res.json()) as { transfer: Transfer }).transfer
    if (!list.value.some((t) => t.id === started.id)) put(started)
    return true
  }
}

export function filesTransfer(m: MachineId): 'ok' | 'offline' | 'outdated' {
  if (m === 'local') return 'ok'
  const manage = filesManage(m)
  if (manage !== 'ok') return manage
  return machineOf(m)?.features?.includes('files-transfer') ? 'ok' : 'outdated'
}

export function resetTransfers(): void {
  stopListening?.()
  stopListening = null
  empty()
  planning = 0
  transferPlanning.value = false
}
