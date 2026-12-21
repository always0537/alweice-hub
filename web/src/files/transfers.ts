// Transfers between machines (PRD-39 I14), all of them run by this computer's core: one list for
// the whole page, read when first asked for and then kept up by `transfers.changed` events, read
// again when events may have been missed (a resync). Signing out or locking empties it; it is
// read again once the page is usable. Every call goes to this computer's core only.
import { computed, effectScope, ref, type Ref, watch } from 'vue'
import { ApiError, LONG_TIMEOUT_MS, type MachineId, request } from '../api'
import { onAgentEvent, onResync } from '../events'
import { lockState } from '../lock'
import { machineOf } from '../machines'
import { session } from '../session'
import { filesManage } from './manage'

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
/** While a read is on the way: what events brought meanwhile, newer than what it gives. */
let heard: { put: Map<string, Transfer>; cleared: Set<string> } | null = null
/** Bumped by every read and by emptying: an older read that comes back is dropped. */
let reads = 0
let stopListening: (() => void) | null = null
// The list outlives whatever first asked for it (a component): its watch must not stop with it.
const detached = effectScope(true)
const unfinished = detached.run(() =>
  computed(() => list.value.filter((t) => isUnfinished(t)).length),
)!

const usable = () => session.phase === 'ready' && session.signedIn && !lockState.locked

export const isUnfinished = (t: Transfer) =>
  t.state === 'queued' || t.state === 'running' || t.state === 'waiting'

/** Puts `t` on the list: in place of the one with its id, or first as the newest. */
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
  // Each fresh one was put first when it came: the last heard is the newest.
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

/** Every transfer, the newest first; the same list for every caller. */
export function transfers(): Ref<Transfer[]> {
  if (!stopListening) {
    listen()
    void read()
  }
  return list
}

/** Whether the list was read: `loading` until it was, `error` when the last read failed. */
export function transfersStatus(): Ref<TransfersStatus> {
  transfers()
  return status
}

/** Reads the list again (after it failed to load). */
export function reloadTransfers(): Promise<void> {
  if (!stopListening) listen()
  return read()
}

/** How many transfers are queued, running or waiting. */
export function unfinishedCount(): Ref<number> {
  transfers()
  return unfinished
}

/**
 * How many unfinished transfers go through machine `m`: from or to it, or every one for this
 * computer, whose core runs them all.
 */
export function unfinishedOn(m: MachineId): number {
  return transfers().value.filter(
    (t) => isUnfinished(t) && (m === 'local' || t.from === m || t.to === m),
  ).length
}

const transferPath = (id: string, what: string) =>
  `/api/transfers/${encodeURIComponent(id)}/${what}`

/** A transfer the core no longer has means the list is behind: it is read again. */
async function onTransfer(method: string, path: string, timeoutMs?: number): Promise<Response> {
  try {
    return await request(method, path, undefined, timeoutMs, { apiErrors: true })
  } catch (e) {
    if (e instanceof ApiError && e.code === 'TRANSFER_NOT_FOUND') await read()
    throw e
  }
}

/** Stops transfer `id`; what was copied stays. */
export async function cancelTransfer(id: string): Promise<void> {
  // The core answers once the copying stopped, which can take a while.
  const res = await onTransfer('POST', transferPath(id, 'cancel'), LONG_TIMEOUT_MS)
  put(((await res.json()) as { transfer: Transfer }).transfer)
}

/** Takes every finished transfer off the list. */
export async function clearFinished(): Promise<void> {
  const res = await request('POST', '/api/transfers/clear', undefined, undefined, {
    apiErrors: true,
  })
  drop(((await res.json()) as { cleared: string[] }).cleared)
}

/** The items of transfer `id` that failed or took another name. */
export async function results(id: string): Promise<TransferResult[]> {
  const res = await onTransfer('GET', transferPath(id, 'results'))
  return ((await res.json()) as { items: TransferResult[] }).items
}

/**
 * Whether machine `m` can be one end of a transfer now: as `filesManage` says, and `outdated`
 * for a Hub without transfers.
 */
export function filesTransfer(m: MachineId): 'ok' | 'offline' | 'outdated' {
  if (m === 'local') return 'ok'
  const manage = filesManage(m)
  if (manage !== 'ok') return manage
  return machineOf(m)?.features?.includes('files-transfer') ? 'ok' : 'outdated'
}

/** Forgets the list, as a page that never asked for it; for tests. */
export function resetTransfers(): void {
  stopListening?.()
  stopListening = null
  empty()
}
