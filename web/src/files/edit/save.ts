// Saving what the user typed (PRD-40), a second after they stop. One save of a file is on its way
// at a time; what is typed meanwhile waits for it. A save goes to the core before the function
// that starts it returns, as a page being left gives no later moment.
import { ChangeSet, type Text } from '@codemirror/state'
import { watch } from 'vue'
import { ApiError } from '../../api'
import {
  codeOf,
  type EditText,
  type Eol,
  readEdit,
  type SaveBody,
  type Saved,
  saveEdit,
} from './api'
import { answered } from './away'
import { spanOf, wireOf } from './changes'
import { checkOfDoc } from './check'
import {
  applied,
  ask,
  canAsk,
  failureOf,
  isBlocked,
  isEditing,
  look,
  readNow,
  refused,
  take,
  takeFormat,
  takeOwn,
  wentAway,
} from './disk'
import {
  entries,
  type Entry,
  isKept,
  rebase,
  refresh,
  type Sent,
  showText,
  statKey,
  textOf,
  unsaved,
} from './entry'
import type { Notice } from './notice'

const TYPING_MS = 1000

interface Plan {
  /** `null`: the file is made again. */
  base: string | null
  from: Text
  changes: ChangeSet
  encoding: string
  eol: Eol
  bom: boolean
  /** What others wrote, that the user chose to write over. */
  over?: EditText
}

/**
 * Not dropped nor being handed over, and still with a text: a Hub that cannot edit any more takes
 * it away.
 */
const hasText = (e: Entry) => isKept(e) && !e.held && e.doc.state !== null
/** What the user chose may be written. */
const canWrite = (e: Entry) =>
  !e.held && e.doc.phase === 'ready' && e.doc.state !== null && e.away === null && canAsk(e)
/** What is typed may be saved without asking. */
const canSave = (e: Entry) =>
  canWrite(e) && e.doc.readonly === null && !e.gone && e.theirs === null

const planOf = (e: Entry): Plan => ({
  base: e.baseHash,
  from: e.base,
  changes: e.changes,
  encoding: e.doc.encoding,
  eol: e.doc.eol,
  bom: e.bom,
})

/**
 * Runs `task` as the one thing that writes the file. It starts at once, so its first request goes
 * out before this returns. The caller waits until nothing is `running`, and awaits nothing between
 * seeing that and this: all who waited for the same save go on together, and only one may start.
 */
function exclusive<T>(e: Entry, task: () => Promise<T>): Promise<T> {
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

// What the user chose waits for what is running, and a lot may happen until then. It is about what
// they saw when they chose: `rev` is another once the text shown was replaced (their words
// discarded, others' loaded), `baseHash` once something of theirs was saved.

/** The disk may not have `base`. */
const mayDiffer = (e: Entry) => e.theirs !== null || e.unread !== null

export function typed(e: Entry): void {
  clearTimeout(e.timer)
  e.timer = setTimeout(() => {
    e.timer = undefined
    if (!unsaved(e)) {
      // Taken back while others had changed the file: there is nothing to choose any more.
      if (mayDiffer(e)) e.ask = true
      look(e)
    }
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
  const doc = e.doc.state?.doc
  // Each its own: words a read got in the way of were not tried when an older save failed.
  if (e.failure !== null && e.failedAt === doc) return
  if (e.unread !== null && e.unreadAt === doc) return
  autosave(e)
}

/** Waits for words that show once what they were typed into was read, unless it cannot be. */
function shown(e: Entry): Promise<void> {
  return new Promise((resolve) => {
    const stop = watch(
      () => [entries.size, e.doc.phase, e.doc.stuck],
      () => {
        if (isKept(e) && e.draft !== null && !e.doc.stuck) return
        // Not at once: the first call comes before `stop` is there.
        void Promise.resolve().then(() => stop())
        resolve()
      },
      { immediate: true, flush: 'sync' },
    )
  })
}

/** Saves now; whether everything typed until now is on the disk. */
export async function flush(e: Entry): Promise<boolean> {
  // Only then: a page going away gives a save no later moment.
  if (e.finding) await e.found
  if (e.draft !== null) await shown(e)
  if (e.draft !== null || e.heldBack) return false
  while (isKept(e) && unsaved(e)) {
    if (e.running) {
      await e.running
      continue
    }
    if (!canSave(e)) return false
    const before = e.baseHash
    if (await exclusive(e, () => save(e))) return true
    // Unless an earlier save turned out to be on the disk: then the rest goes now.
    if (e.baseHash === before) return false
  }
  return !unsaved(e)
}

/**
 * Saves what is unsaved to `path`, where the file is by now: before `e` itself goes there, as
 * another file's words still have that path. Whether nothing is left to save.
 */
export async function saveTo(e: Entry, path: string): Promise<boolean> {
  while (isKept(e) && unsaved(e)) {
    if (e.running) {
      await e.running
      continue
    }
    // That it is gone from the path it had says nothing.
    if (!canWrite(e) || e.doc.readonly !== null || e.theirs !== null) return false
    if ((await exclusive(e, () => send(e, planOf(e), { path }))) !== null) return false
  }
  return true
}

/** The page is going away or about to lock: what is not saved goes now. */
export function saveLeaving(e: Entry): void {
  if (!unsaved(e)) return
  stopTimer(e)
  if (!e.running && canSave(e)) void exclusive(e, () => save(e, true))
}

async function save(e: Entry, leaving = false, convert = false): Promise<boolean> {
  const { doc } = e.doc.state!
  const error = await send(e, planOf(e), { leaving, convert })
  return error === null || (await failed(e, error, doc))
}

/** Sends the text shown as it is now; the error, or `null` when it was saved. */
async function send(
  e: Entry,
  plan: Plan,
  { leaving = false, convert = false, path }: { leaving?: boolean; convert?: boolean; path?: string } = {},
): Promise<unknown> {
  stopTimer(e)
  const doc = e.doc.state!.doc
  const sent: Sent = {
    doc,
    changes: e.changes,
    rest: ChangeSet.empty(doc.length),
    over: plan.over ?? null,
  }
  e.sents = [...e.sents.filter((s) => !s.doc.eq(doc)), sent]
  refresh(e)
  const body: SaveBody = {
    path: path ?? e.path,
    base: plan.base,
    encoding: plan.encoding,
    eol: plan.eol,
    changes: wireOf(plan.changes, plan.from, doc),
    check: checkOfDoc(doc),
  }
  if (convert) body.convert = 'utf-8'
  if (plan.base === null) {
    body.changes = [{ from: 0, to: 0, insert: doc.toString() }]
    body.bom = plan.bom
  }
  for (;;) {
    try {
      const saved = await saveEdit(e.machine, body, leaving)
      if (isKept(e)) landed(e, sent, saved, plan, convert)
      return null
    } catch (error) {
      if (!isKept(e) || e.held) return error
      // Renamed in the Hub while the save was on its way.
      if (path === undefined && codeOf(error) === 'ITEM_GONE' && body.path !== e.path) {
        body.path = e.path
        continue
      }
      if (codeOf(error) !== 'CHECK_FAILED' || body.full || body.base === null) return error
      // The core and this page count positions differently: the whole text has none.
      body.full = true
      body.changes = [{ from: 0, to: plan.from.length, insert: doc.toString() }]
    }
  }
}

function landed(e: Entry, sent: Sent, saved: Saved, plan: Plan, convert: boolean): void {
  e.size = saved.size
  e.known = statKey(saved)
  e.gone = false
  // Not there, said while this was on its way: that may be from before it was written.
  if (e.stat !== null && statKey(e.stat) === 'gone') e.ask = true
  answered(e)
  e.doc.encoding = convert ? 'utf-8' : plan.encoding
  e.doc.eol = plan.eol
  e.bom = plan.bom && !convert
  if (convert) e.picked = null
  // It could be written after all.
  if (e.doc.readonly !== 'unreadable') e.doc.readonly = null
  rebase(e, sent.doc, sent.rest, saved.hash)
  refresh(e)
}

/**
 * What to do about a save of `sent` that was not answered with `200`; whether that text is on the
 * disk after all.
 * `chosen`: the user chose it, about a file deleted or changed.
 */
async function failed(
  e: Entry,
  error: unknown,
  sent: Text,
  chosen = false,
): Promise<boolean> {
  if (!isKept(e)) return false
  // It may be on the disk all the same, so what was sent is kept: `recover` compares.
  if (await isBlocked(e, error)) return false
  // Being handed over, nothing may follow from it now: `recover` compares when the tab is put back.
  if (!isKept(e) || e.held) return false
  answered(e)
  const code = codeOf(error)
  if (code === 'CHANGED') {
    // By this very save, when it arrived twice or its first answer was lost.
    const before = e.baseHash
    await ask(e)
    if (!isKept(e)) return false
    // Also an earlier text whose answer was lost: that one being there does not save this one.
    if (e.baseHash !== before) return !unsaved(e) || e.base.eq(sent)
    if (e.unread !== null || !canSave(e)) return false
    if (e.refusedAt !== sent) {
      e.refusedAt = sent
      typed(e)
      return false
    }
  }
  // Refused: it is not on the disk.
  e.sents = []
  if (code === 'ITEM_GONE') {
    wentAway(e)
    return false
  }
  const notice: Notice =
    code === 'UNENCODABLE' ? { kind: 'unencodable', detail: detailOf(error) } : failureOf(error)
  if (chosen) {
    e.attempt = notice
  } else {
    e.failure = notice
    e.failedAt = sent
  }
  refresh(e)
  if (code === 'PATH_LOCKED') await readLock(e)
  if (code === 'BAD_REQUEST' && !chosen) await readBase(e)
  return false
}

const detailOf = (error: unknown) => (error instanceof ApiError ? error.detail : undefined)

/** The core refuses to write a file of its own, without saying which kind it is. */
async function readLock(e: Entry): Promise<void> {
  try {
    const r = await readEdit(e.machine, e.path, {
      known: e.baseHash,
      editing: isEditing(e),
    })
    if (isKept(e) && r.lock !== null) e.doc.readonly = r.lock
  } catch {
    // The next save is refused again, and asks again.
  }
}

/** The changes did not fit the file: works them out anew from what it really holds. */
async function readBase(e: Entry): Promise<void> {
  let r: EditText
  try {
    r = await readWhole(e)
  } catch {
    return
  }
  if (!hasText(e)) return
  if (r.hash !== e.baseHash) {
    applied(e, r)
    return
  }
  e.base = textOf(r.text)
  e.changes = spanOf(e.base, e.doc.state!.doc)
  refresh(e)
}

/** Without `known`, the text always comes. */
const readWhole = async (e: Entry) => (await readNow(e, isEditing(e))) as EditText

/** Tries again what failed, also in a file that has become one that cannot be edited. */
export async function retrySave(e: Entry): Promise<void> {
  while (e.running) await e.running
  if (!isKept(e) || !unsaved(e) || (e.failure ?? e.unread) === null) return
  if (canWrite(e) && !e.gone && e.theirs === null) await exclusive(e, () => save(e))
}

export async function theirs(e: Entry): Promise<{ text: string; hash: string }> {
  const nothing = { text: '', hash: '' }
  if (!isKept(e) || e.away !== null || !canAsk(e)) return nothing
  const { epoch } = e
  // Something newer is known of the file, or is about to be.
  const late = () => !isKept(e) || e.running !== null || e.epoch !== epoch
  try {
    const r = await readWhole(e)
    if (!late()) {
      applied(e, r)
      resume(e)
    }
    return { text: r.text, hash: r.hash }
  } catch (error) {
    // Any other reason is the caller's to tell: nothing was to be saved, so no notice is about it.
    const blocked = await isBlocked(e, error)
    if (!blocked && !late() && hasText(e) && codeOf(error) === 'FILE_NOT_FOUND') wentAway(e)
    return nothing
  }
}

export async function keepMine(
  e: Entry,
  seen: string,
  convert = false,
): Promise<'saved' | 'stale' | 'failed'> {
  if (unsaved(e) && !canWrite(e)) return 'failed'
  const { rev } = e.doc
  while (e.running) await e.running
  if (!isKept(e)) return 'failed'
  if (e.doc.rev !== rev) return 'stale'
  if (!unsaved(e)) return 'saved'
  if (!canWrite(e)) return 'failed'
  return exclusive(e, () => writeOver(e, seen, convert))
}

async function writeOver(
  e: Entry,
  seen: string,
  convert: boolean,
): Promise<'saved' | 'stale' | 'failed'> {
  // Settled by itself meanwhile.
  if (e.theirs === null && !e.gone) return (await save(e, false, convert)) ? 'saved' : 'failed'
  const { rev } = e.doc
  e.attempt = null
  refresh(e)
  let r: EditText
  try {
    r = await readWhole(e)
  } catch (error) {
    if ((await isBlocked(e, error)) || !hasText(e)) return 'failed'
    refused(e, error, true)
    return e.gone ? 'stale' : 'failed'
  }
  if (!hasText(e)) return 'failed'
  // The rest of what was typed, when the disk has something of the user's own by now.
  const goOn = async () => {
    if (e.doc.rev !== rev) return 'stale'
    if (!unsaved(e)) return 'saved'
    if (!canSave(e)) return 'stale'
    return (await save(e, false, convert)) ? 'saved' : 'failed'
  }
  if (!unsaved(e) || e.doc.rev !== rev) {
    // Discarded meanwhile: there is no mine to write any more, whatever was typed since.
    applied(e, r)
    return 'stale'
  }
  if (r.hash !== seen) {
    applied(e, r)
    return goOn()
  }
  if (takeOwn(e, r)) {
    e.known = statKey(r)
    e.size = r.size
    refresh(e)
    return goOn()
  }
  const from = textOf(r.text)
  const { doc } = e.doc.state!
  const changes = spanOf(from, doc)
  const { encoding, eol, bom } = r
  // `seen`, not what was just read again: between that read and the write it may change once more.
  const plan = { base: seen, from, changes, encoding, eol, bom, over: r }
  const error = await send(e, plan, { convert })
  if (error === null || (await failed(e, error, doc, true))) return 'saved'
  if (!isKept(e)) return 'failed'
  const code = codeOf(error)
  if (code === 'CHANGED' && e.unread === null) return goOn()
  return code === 'CHANGED' || code === 'ITEM_GONE' ? 'stale' : 'failed'
}

export async function useTheirs(e: Entry): Promise<void> {
  if (!canWrite(e) || e.theirs === null) return
  const { doc } = e.doc.state!
  while (e.running) await e.running
  if (!isKept(e) || !canWrite(e) || e.theirs === null) return
  await exclusive(e, async () => {
    try {
      const r = await readWhole(e)
      if (!hasText(e)) return
      if (e.doc.state!.doc !== doc) {
        // Typed since: those words were not among the ones given up.
        applied(e, r)
        return
      }
      stopTimer(e)
      e.size = r.size
      e.known = statKey(r)
      take(e, r)
      refresh(e)
    } catch (error) {
      if (!(await isBlocked(e, error)) && hasText(e)) refused(e, error, true)
    }
  })
}

/** Whether the notice says so: not with nothing unsaved, nor while nothing can be reached. */
const toldGone = (e: Entry) => e.gone && unsaved(e) && canWrite(e)

export async function saveAgain(e: Entry, convert = false): Promise<void> {
  // Only a file the user was told is gone, which may come about while this waits.
  if (!toldGone(e)) return
  const { baseHash } = e
  const { rev } = e.doc
  while (e.running) await e.running
  // Discarded meanwhile, or made again already: a file deleted after that is another matter.
  if (e.doc.rev !== rev || e.baseHash !== baseHash) return
  if (!isKept(e) || !unsaved(e) || !e.gone || !canWrite(e)) return
  await exclusive(e, async () => {
    e.attempt = null
    refresh(e)
    const { doc } = e.doc.state!
    const error = await send(e, { ...planOf(e), base: null }, { convert })
    if (error !== null) await failed(e, error, doc, true)
  })
}

export async function convertToUtf8(e: Entry): Promise<void> {
  if (!canWrite(e)) return
  const gone = toldGone(e)
  const seen = e.doc.theirsHash
  const { baseHash } = e
  const { rev } = e.doc
  while (e.running) await e.running
  if (!isKept(e) || !canWrite(e) || e.doc.rev !== rev) return
  // Found out while this waited: the user has not seen it, so has not decided about it.
  if ((e.gone && !(gone && e.baseHash === baseHash)) || (e.theirs !== null && e.theirs !== seen)) return
  if (unsaved(e) && e.gone) return saveAgain(e, true)
  if (unsaved(e) && e.theirs !== null) {
    await keepMine(e, e.theirs, true)
    return
  }
  if (canSave(e)) await exclusive(e, () => save(e, false, true))
}

export async function reopenWith(e: Entry, encoding: string): Promise<void> {
  let done = false
  while (!done) {
    if (!isKept(e) || e.doc.stuck || !canWrite(e) || !(await flush(e))) return
    while (e.running) await e.running
    // Typed meanwhile: saved first, as it would be lost otherwise.
    if (unsaved(e)) continue
    done = await exclusive(e, async () => {
      try {
        const opts = { encoding, editing: isEditing(e) }
        const r = (await readEdit(e.machine, e.path, opts)) as EditText
        if (!hasText(e)) return true
        if (unsaved(e)) return false
        e.picked = encoding
        e.size = r.size
        e.known = statKey(r)
        take(e, r)
        refresh(e)
      } catch (error) {
        // Otherwise what is shown stays, as it was read before.
        const blocked = await isBlocked(e, error)
        if (!blocked && hasText(e) && codeOf(error) === 'FILE_NOT_FOUND') wentAway(e)
      }
      return true
    })
  }
}

export function discard(e: Entry): void {
  if (!unsaved(e)) return
  stopTimer(e)
  const last = e.sents.at(-1)
  if (last?.over && !e.gone) goBackTo(e, last, last.over)
  else goBackToBase(e)
  e.discarded = e.doc.state!.doc
  e.failure = null
  e.unread = null
  e.attempt = null
  e.theirs = null
  refresh(e)
  look(e)
}

/**
 * Shows what others wrote while `sent` is, or may be, written over it. Should it be, theirs is
 * saved again after it; `base` is older than theirs, and nobody wants it back.
 */
function goBackTo(e: Entry, sent: Sent, theirs: EditText): void {
  const text = textOf(theirs.text)
  // A read on its way compares with the `base` there was.
  e.epoch++
  e.base = text
  e.baseHash = theirs.hash
  e.changes = ChangeSet.empty(text.length)
  // Changed in place: the save on its way holds it.
  sent.changes = spanOf(text, sent.doc)
  sent.rest = spanOf(sent.doc, text)
  e.sents = [sent]
  takeFormat(e, theirs)
  showText(e, text)
  e.ask = true
}

function goBackToBase(e: Entry): void {
  // What was sent and not answered may be on the disk, or get there: then this is one more change,
  // saved after it. Not when the file is known to be gone or to have what others wrote.
  const back = e.changes.invert(e.base)
  const inDoubt = mayDiffer(e)
  if (e.running || (!e.gone && e.theirs === null)) {
    for (const s of e.sents) s.rest = s.rest.compose(back)
  } else {
    e.sents = []
  }
  e.changes = ChangeSet.empty(e.base.length)
  showText(e, e.base)
  // Nor is anything left that would settle what was sent, but the disk.
  if (inDoubt || e.sents.length > 0) e.ask = true
}
