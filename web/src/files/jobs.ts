// The copy and move jobs of each machine (PRD-38 I13), as one list per machine shared by every
// part of the page: read once when first asked for, then kept up by `files.job` events, and read
// again whenever events may have been missed (a resync, the machine connected again). Signing
// out or locking empties every list; it is read again once the page is usable.
import { effectScope, ref, type Ref, watch, type WatchStopHandle } from 'vue'
import { ApiError, type MachineId, request } from '../api'
import { onAgentEvent, onMachineResync, onResync } from '../events'
import { lockState } from '../lock'
import { machineOf } from '../machines'
import { session } from '../session'
import { texts } from '../texts'
import { timeoutOf } from './api'
import type { Answers, Conflict } from './manage'

export interface Job {
  id: string
  op: 'copy' | 'move'
  dest: string
  state: 'checking' | 'asking' | 'running' | 'done' | 'cancelled'
  conflicts: Conflict[]
  /** Progress: what was dealt with, skipped and failed included. */
  done: number
  /** The files put at the destination. */
  ok: number
  total: number
  bytes: number
  totalBytes: number
  current: string | null
  results: { rel: string; error: { code: string; message: string } }[]
  at: number
}

/** The most sources one job takes (the core's limit). */
const MAX_SOURCES = 1000

interface MachineJobs {
  list: Ref<Job[]>
  /** While a read is on the way: the jobs events brought meanwhile, newer than what it gives. */
  heard: Map<string, Job> | null
  /** Bumped by every read and by emptying: an older read that comes back is dropped. */
  reads: number
  stopState: WatchStopHandle
}

const machines = new Map<MachineId, MachineJobs>()
let stopListening: (() => void) | null = null
// The lists outlive whatever first asked for them (a component, mounted while the panel shows):
// their watches must not stop with it.
const detached = effectScope(true)

const usable = () => session.phase === 'ready' && session.signedIn && !lockState.locked

function put(list: Ref<Job[]>, job: Job) {
  const at = list.value.findIndex((j) => j.id === job.id)
  if (at === -1) list.value = [...list.value, job]
  else list.value = list.value.map((j, i) => (i === at ? job : j))
}

async function read(m: MachineId) {
  const mj = machines.get(m)
  if (!mj || !usable()) return
  const mine = ++mj.reads
  mj.heard = new Map()
  let jobs: Job[]
  try {
    const res = await request('GET', '/api/files/jobs', undefined, timeoutOf(m), {
      machine: m,
      apiErrors: true,
      quiet: true,
    })
    jobs = ((await res.json()) as { jobs: Job[] }).jobs
  } catch {
    // Kept as it is; the next resync or reconnection reads it again.
    if (mj.reads === mine) mj.heard = null
    return
  }
  if (mj.reads !== mine) return
  const heard = mj.heard
  mj.heard = null
  const list = jobs.map((j) => heard.get(j.id) ?? j)
  for (const [id, job] of heard) if (!list.some((j) => j.id === id)) list.push(job)
  mj.list.value = list
}

/** Reads machine `m`'s jobs again, when they may be behind what the core has. */
export function refreshJobs(m: MachineId): Promise<void> {
  return read(m)
}

function empty() {
  for (const mj of machines.values()) {
    mj.reads++
    mj.heard = null
    mj.list.value = []
  }
}

function listen() {
  const stops = [
    onAgentEvent((e) => {
      if (e.type !== 'files.job') return
      const job = (e.data as { job?: Job } | null)?.job
      const mj = machines.get(e.machine)
      if (!mj || !job || typeof job.id !== 'string') return
      mj.heard?.set(job.id, job)
      put(mj.list, job)
    }),
    onResync(() => void read('local')),
    onMachineResync((m) => void read(m)),
    detached.run(() =>
      watch(usable, (now) => {
        if (!now) empty()
        else for (const m of machines.keys()) void read(m)
      }),
    )!,
  ]
  stopListening = () => {
    for (const stop of stops) stop()
  }
}

/** Machine `m`'s jobs, oldest first; the same list for every caller. */
export function jobs(m: MachineId): Ref<Job[]> {
  const known = machines.get(m)
  if (known) return known.list
  if (!stopListening) listen()
  const list = ref<Job[]>([])
  const stopState = detached.run(() =>
    watch(
      () => (m === 'local' ? 'connected' : machineOf(m)?.state),
      (state, before) => {
        if (state === 'connected' && before !== 'connected') void read(m)
      },
    ),
  )!
  machines.set(m, { list, heard: null, reads: 0, stopState })
  void read(m)
  return list
}

/** Forgets every list, as a page that never asked for one; for tests. */
export function resetJobs(): void {
  for (const mj of machines.values()) mj.stopState()
  machines.clear()
  stopListening?.()
  stopListening = null
}

async function call(m: MachineId, path: string, body?: unknown): Promise<Response> {
  return request('POST', path, body, timeoutOf(m), { machine: m, apiErrors: true })
}

/**
 * Calls the job route `path` of machine `m`. A job the core no longer has, or that stopped
 * asking, means the list is behind: it is read again before the error is thrown.
 */
async function onJob(m: MachineId, path: string, body?: unknown): Promise<Response> {
  try {
    return await call(m, path, body)
  } catch (e) {
    if (e instanceof ApiError && (e.code === 'JOB_NOT_FOUND' || e.code === 'JOB_NOT_ASKING')) {
      await read(m)
    }
    throw e
  }
}

const stage = { checking: 0, asking: 1, running: 2, done: 3, cancelled: 3 } as const

/**
 * Puts the job an answer gave on machine `m`'s list, unless an event already brought a later
 * state of it: the event can come first, and the answer is the older of the two then.
 */
function keep(m: MachineId, job: Job): Job {
  const mj = machines.get(m)
  const known = mj?.list.value.find((j) => j.id === job.id)
  const later =
    known !== undefined &&
    (stage[known.state] > stage[job.state] ||
      (stage[known.state] === stage[job.state] && known.done > job.done))
  if (mj && !later) put(mj.list, job)
  return job
}

/** Starts copying or moving `sources` into `dest` on machine `m`. */
export async function startJob(
  m: MachineId,
  op: 'copy' | 'move',
  sources: string[],
  dest: string,
): Promise<Job> {
  if (sources.length > MAX_SOURCES) {
    throw new ApiError(0, 'TOO_MANY', texts.pasteTooMany(MAX_SOURCES))
  }
  const res = await call(m, '/api/files/jobs', { op, sources, dest })
  return keep(m, ((await res.json()) as { job: Job }).job)
}

const jobPath = (id: string, what: string) => `/api/files/jobs/${encodeURIComponent(id)}/${what}`

/** Answers the conflicts of job `id` on machine `m` (keys are their `rel`). */
export async function answerJob(m: MachineId, id: string, answers: Answers): Promise<Job> {
  const res = await onJob(m, jobPath(id, 'answer'), { answers })
  return keep(m, ((await res.json()) as { job: Job }).job)
}

/** Stops job `id` on machine `m`; what is done stays done. */
export async function cancelJob(m: MachineId, id: string): Promise<void> {
  await onJob(m, jobPath(id, 'cancel'))
}

/**
 * Takes the finished job `id` off machine `m`'s list. The core keeps a job still going, so only
 * a finished one leaves this list.
 */
export async function dismissJob(m: MachineId, id: string): Promise<void> {
  await onJob(m, jobPath(id, 'dismiss'))
  const mj = machines.get(m)
  if (!mj) return
  mj.list.value = mj.list.value.filter(
    (j) => j.id !== id || (j.state !== 'done' && j.state !== 'cancelled'),
  )
}
