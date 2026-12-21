// How the paste jobs end (PRD-38 C6b): once a job is seen finished, done or cancelled (as it
// ends, or already so when the list is first read), its result goes in the panel's notice and the
// job is dismissed, once per window. A move this window started takes its tabs and panel places
// along to where the items went.
import { effectScope, type Ref, watch, type WatchStopHandle } from 'vue'
import type { MachineId } from '../api'
import { texts } from '../texts'
import { dismissJob, type Job, jobs, startJob } from './jobs'
import { retargetPath } from './manage'
import { notify, type NoticeItem } from './notice'
import { baseName, joinPath, pathKey } from './path'

/** The top items of the jobs this window started, by machine and id. */
const started = new Map<string, string[]>()
/** The jobs whose end was told in this window, by machine and id. */
const told = new Set<string>()
/** Jobs being started per machine: their ends wait until their items are known. */
const starting = new Map<MachineId, number>()
const followed = new Map<MachineId, { list: Ref<Job[]>; stop: WatchStopHandle }>()
// Kept past whatever first asked (a component of the panel): a job ending while the panel is
// closed is still told, and a move still followed.
const detached = effectScope(true)

const keyOf = (m: MachineId, id: string) => `${m}\u0000${id}`
const finished = (j: Job) => j.state === 'done' || j.state === 'cancelled'
const lastName = (rel: string) =>
  rel
    .split(/[\\/]/)
    .filter((n) => n !== '')
    .at(-1) ?? rel
/** A result for a whole source refused before the work began. */
const refusedFirst = (r: Job['results'][number]) =>
  !/[\\/]/.test(r.rel) && (r.error.code === 'PATH_LOCKED' || r.error.code === 'ITEM_GONE')
const firstName = (rel: string) => rel.split(/[\\/]/).find((n) => n !== '') ?? rel

function itemsOf(m: MachineId, job: Job, sources: string[] | null): NoticeItem[] {
  const items: NoticeItem[] = job.results.map((r) => ({ name: lastName(r.rel), error: r.error }))
  // Only one top item gives the name of what was done; else a count says it.
  const name = sources?.length === 1 ? baseName(m, sources[0]!) : texts.oneItem
  // How the core counts (PRD38-S3): a copy raises `done` only for what it got through (or was
  // told to skip); a move on one disk raises it also for what failed. A source refused before
  // the work began (gone, or a protected item moved) has a result but is in neither `done` nor
  // `total`, so it is not taken off a move's `done`.
  const counted = job.results.filter((r) => !refusedFirst(r)).length
  const ok = job.op === 'copy' ? job.done : Math.max(0, job.done - counted)
  for (let i = 0; i < ok; i++) items.push({ name })
  return items
}

/**
 * Takes the tabs and panel places of each item moved along. Not for an item that failed in part,
 * nor one asked about: skipped, it stayed; kept both, it took a name not known here.
 */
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
  // Nothing done and nothing failed (moved where it already was, called off before it began):
  // nothing to tell.
  if (items.length > 0) notify({ action: job.op === 'move' ? 'Moved' : 'Copied', items })
  if (job.op === 'move' && job.state === 'done' && sources) followMove(m, job, sources)
  // Another window may dismiss it first; either way it is off the list.
  void dismissJob(m, job.id).catch(() => {})
}

function look(m: MachineId) {
  if ((starting.get(m) ?? 0) > 0) return
  const list = followed.get(m)?.list.value ?? []
  for (const job of list) if (finished(job)) finish(m, job)
}

/** Tells the ends of machine `m`'s jobs from now on. */
export function followJobs(m: MachineId): void {
  const list = jobs(m)
  const known = followed.get(m)
  if (known?.list === list) return
  known?.stop()
  const stop = detached.run(() => watch(list, () => look(m)))!
  followed.set(m, { list, stop })
  look(m)
}

/**
 * Starts copying or moving `sources` into `dest` on machine `m`, as `startJob`, remembering them:
 * its end then names the item, and a move takes its tabs along.
 */
export async function startPaste(
  m: MachineId,
  op: 'copy' | 'move',
  sources: string[],
  dest: string,
): Promise<Job> {
  followJobs(m)
  // The job can end, by its events, before its start is answered: its end waits for the answer,
  // which gives its id.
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

/** Forgets every job followed, told and started; for tests. */
export function resetPasteResults(): void {
  for (const f of followed.values()) f.stop()
  followed.clear()
  started.clear()
  told.clear()
  starting.clear()
}
