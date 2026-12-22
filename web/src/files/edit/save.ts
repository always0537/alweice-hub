// Saving what the user typed (PRD-40), a second after they stop. One save of a file is on its way
// at a time; what is typed meanwhile waits for it. A save goes to the core before the function
// that starts it returns, as a page being left gives no later moment.
import { ChangeSet, type Text } from '@codemirror/state'
import { ApiError } from '../../api'
import { type Saved, type SaveBody, saveEdit } from './api'
import { wireOf } from './changes'
import { checkOfDoc } from './check'
import { ask, canAsk, look } from './disk'
import { type Entry, isKept, rebase, refresh, type Sent, statKey, unsaved } from './entry'

const TYPING_MS = 1000

/** What a save is made to, and how. */
interface Plan {
  base: string
  from: Text
  changes: ChangeSet
}

const canSave = (e: Entry) =>
  e.doc.phase === 'ready' && e.doc.state !== null && e.doc.readonly === null && canAsk(e)

/**
 * Runs `task` as the one thing that writes the file. It starts at once, so its first request goes
 * out before this returns; the caller sees to it that nothing else is `running`.
 */
function exclusive(e: Entry, task: () => Promise<boolean>): Promise<boolean> {
  // A read on its way may be of the content before this.
  e.epoch++
  const result = task()
  const end = () => {
    e.running = null
    if (!isKept(e)) return
    resume(e)
    look(e)
  }
  e.running = result.then(end, end)
  return e.running.then(() => result)
}

/** The user typed. */
export function typed(e: Entry): void {
  clearTimeout(e.timer)
  e.timer = setTimeout(() => {
    e.timer = undefined
    autosave(e)
  }, TYPING_MS)
}

export function stopTimer(e: Entry): void {
  clearTimeout(e.timer)
  e.timer = undefined
}

function autosave(e: Entry): void {
  // While one is on its way: its end goes on with the rest (`resume`).
  if (isKept(e) && !e.running && unsaved(e) && canSave(e)) void exclusive(e, () => save(e))
}

/** Saves what is left, unless the user is typing or the same content just failed. */
export function resume(e: Entry): void {
  if (e.timer !== undefined) return
  if (e.failure !== null && e.failedAt === e.doc.state?.doc) return
  autosave(e)
}

/** Saves now; whether everything typed until now is on the disk. */
export async function flush(e: Entry): Promise<boolean> {
  while (isKept(e) && unsaved(e)) {
    if (e.running) {
      await e.running
      continue
    }
    if (!canSave(e)) return false
    return exclusive(e, () => save(e))
  }
  return !unsaved(e)
}

/** The page is going away or about to lock: what is not saved goes now. */
export function saveLeaving(e: Entry): void {
  if (!unsaved(e)) return
  stopTimer(e)
  if (!e.running && canSave(e)) void exclusive(e, () => save(e, true))
}

async function save(e: Entry, leaving = false): Promise<boolean> {
  const plan = { base: e.baseHash, from: e.base, changes: e.changes }
  const error = await send(e, plan, leaving)
  return error === null || (await failed(e, error))
}

/** Sends the text shown as it is now; the error, or `null` when it was saved. */
async function send(e: Entry, plan: Plan, leaving: boolean): Promise<unknown> {
  stopTimer(e)
  const doc = e.doc.state!.doc
  const sent: Sent = { doc, rest: ChangeSet.empty(doc.length) }
  e.sents = [...e.sents.filter((s) => !s.doc.eq(doc)), sent]
  refresh(e)
  const body: SaveBody = {
    path: e.path,
    base: plan.base,
    encoding: e.doc.encoding,
    eol: e.doc.eol,
    changes: wireOf(plan.changes, plan.from, doc),
    check: checkOfDoc(doc),
  }
  for (;;) {
    try {
      const saved = await saveEdit(e.machine, body, leaving)
      if (isKept(e)) landed(e, sent, saved)
      return null
    } catch (error) {
      if (!isKept(e)) return error
      if (codeOf(error) !== 'CHECK_FAILED' || body.full) return error
      // The core and this page count positions differently: the whole text has none.
      body.full = true
      body.changes = [{ from: 0, to: plan.from.length, insert: doc.toString() }]
    }
  }
}

const codeOf = (error: unknown) => (error instanceof ApiError ? error.code : null)

function landed(e: Entry, sent: Sent, saved: Saved): void {
  e.size = saved.size
  e.known = statKey(saved)
  e.failure = null
  rebase(e, sent.doc, sent.rest, saved.hash)
  refresh(e)
}

/** What to do about a save that was not answered with `200`; whether it was saved after all. */
async function failed(e: Entry, error: unknown): Promise<boolean> {
  if (!isKept(e)) return false
  const code = codeOf(error)
  if (code === 'LOCKED') return false
  if (code === null || code === 'CHANGED' || code === 'MACHINE_UNREACHABLE') {
    // It may be on the disk all the same: the core says what is.
    const before = e.baseHash
    await ask(e)
    if (!isKept(e)) return false
    if (e.baseHash !== before) return true
    typed(e)
    return false
  }
  e.sents = []
  e.failure = { kind: 'failed', detail: 'FAILED' }
  e.failedAt = e.doc.state!.doc
  refresh(e)
  return false
}

/** Tries again what failed. */
export function retrySave(e: Entry): Promise<boolean> {
  return e.failure === null ? Promise.resolve(false) : flush(e)
}
