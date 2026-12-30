import { effectScope, type Ref, watch, type WatchStopHandle } from 'vue'
import type { MachineId } from '../api'
import { texts } from '../texts'
import { dismissJob, type Job, jobs, startJob } from './jobs'
import { retargetPath } from './manage'
import { notify, type NoticeItem } from './notice'
import { baseName, joinPath, pathKey } from './path'

const started = new Map<string, string[]>()
const told = new Set<string>()
const starting = new Map<MachineId, number>()
const followed = new Map<MachineId, { list: Ref<Job[]>; stop: WatchStopHandle }>()
// Detached: a watch made while a component is set up would stop with that component.
const detached = effectScope(true)

const keyOf = (m: MachineId, id: string) => `${m}\u0000${id}`
const finished = (j: Job) => j.state === 'done' || j.state === 'cancelled'
const lastName = (rel: string) =>
  rel
    .split(/[\\/]/)
    .filter((n) => n !== '')
    .at(-1) ?? rel
const firstName = (rel: string) => rel.split(/[\\/]/).find((n) => n !== '') ?? rel

function itemsOf(m: MachineId, job: Job, sources: string[] | null): NoticeItem[] {
  const items: NoticeItem[] = job.results.map((r) => ({ name: lastName(r.rel), error: r.error }))
  let count = job.ok
  let name: string = texts.oneItem
  if (job.state === 'done' && items.length === 0 && sources && job.ok > 0) {
    count = sources.length
    if (sources.length === 1) name = baseName(m, sources[0]!)
  }
  for (let i = 0; i < count; i++) items.push({ name })
  return items
}

function followMove(m: MachineId, job: Job, sources: string[]) {
  for (const source of sources) {
    const name = baseName(m, source)
    const touches = (rel: string) => pathKey(m, firstName(rel)) === pathKey(m, name)
    if (job.results.some((r) => touches(r.rel)) || job.conflicts.some((c) => touches(c.rel))) {
      continue
    }
    void retargetPath(m, source, joinPath(m, job.dest, name)).catch((e: unknown) =>
      console.error(e),
    )
  }
}

function finish(m: MachineId, job: Job) {
  const key = keyOf(m, job.id)
  if (told.has(key)) return
  told.add(key)
  const sources = started.get(key) ?? null
  started.delete(key)
  const items = itemsOf(m, job, sources)
  if (items.length > 0) {
    const action = job.op === 'move' ? 'Moved' : 'Copied'
    notify(job.state === 'cancelled' ? { action, items, total: job.total } : { action, items })
  }
  if (job.op === 'move' && job.state === 'done' && sources) followMove(m, job, sources)
  void dismissJob(m, job.id).catch(() => {})
}

function look(m: MachineId) {
  if ((starting.get(m) ?? 0) > 0) return
  const list = followed.get(m)?.list.value ?? []
  for (const job of list) if (finished(job)) finish(m, job)
}

export function followJobs(m: MachineId): void {
  const list = jobs(m)
  const known = followed.get(m)
  if (known?.list === list) return
  known?.stop()
  const stop = detached.run(() => watch(list, () => look(m)))!
  followed.set(m, { list, stop })
  look(m)
}

export async function startPaste(
  m: MachineId,
  op: 'copy' | 'move',
  sources: string[],
  dest: string,
): Promise<Job> {
  followJobs(m)
  starting.set(m, (starting.get(m) ?? 0) + 1)
  try {
    const job = await startJob(m, op, sources, dest)
    started.set(keyOf(m, job.id), sources)
    return job
  } finally {
    starting.set(m, starting.get(m)! - 1)
    look(m)
  }
}

export function resetPasteResults(): void {
  for (const f of followed.values()) f.stop()
  followed.clear()
  started.clear()
  told.clear()
  starting.clear()
}
