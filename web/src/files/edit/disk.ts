// Keeping an edited file and the disk together (PRD-40). The watch only says that a file may have
// changed; whether it did is asked of the core, which compares hashes. A read gives way: when
// something newer happened to the entry while it was on its way (`epoch`), its answer is dropped
// and the file is read again.
import { ChangeSet, type Text } from '@codemirror/state'
import { ApiError } from '../../api'
import { lockState } from '../../lock'
import { answered, holdBack, wasLost } from './away'
import { codeOf, type EditSame, type EditText, readEdit } from './api'
import {
  clearContent,
  type Entry,
  hasNoWords,
  isKept,
  rebase,
  refresh,
  setContent,
  showDraft,
  statKey,
  textOf,
  unsaved,
} from './entry'
import type { Notice } from './notice'
import { hub, reachOf } from './reach'
import { resume } from './save'

/** The largest file the core opens for editing; one being edited may have grown past it. */
const OPEN_BYTES = 10 * 1024 * 1024

/** Nothing is sent while locked, but what was typed is kept. */
export const canAsk = (e: Entry) =>
  !lockState.locked && !hub.down && !hub.held && reachOf(e.machine) === 'ok'

/**
 * Reads the file if there is a reason to and nothing is in the way. `again`: also when its machine
 * did not answer the last time.
 */
export function look(e: Entry, again = false): void {
  if (!isKept(e) || e.held || e.finding || e.running) return
  if (e.reach === 'outdated') {
    // It waited only for the unsaved words. Whether a save of words given up arrived does not
    // matter any more: this Hub would not take another one after it.
    if (e.doc.state !== null && hasNoWords(e)) {
      clearContent(e, 'ready')
      refresh(e)
      cannotEdit(e)
    }
    return
  }
  if (e.asking !== null || !canAsk(e)) return
  if (e.away !== null && !again) return
  const changed = e.stat !== null && statKey(e.stat) !== e.known
  if (!changed) e.stat = null
  if (!changed && !e.ask) return
  if (!e.ask && e.doc.phase === 'ready' && statKey(e.stat!) === 'gone') {
    e.stat = null
    wentAway(e)
    return
  }
  void ask(e)
}

export function wentAway(e: Entry): void {
  // A read on its way may have found it still there.
  e.epoch++
  // Whatever comes back at this path is news then.
  if (unsaved(e) && hasNoWords(e)) {
    const { doc } = e.doc.state!
    rebase(e, doc, ChangeSet.empty(doc.length), '')
  }
  if (!e.gone) e.attempt = null
  e.gone = true
  e.theirs = null
  e.known = 'gone'
  refresh(e)
}

/** Whether the file may be larger than one that is opened: its user made it so, or may have. */
export const isEditing = (e: Entry) =>
  unsaved(e) || e.draft !== null || e.size > OPEN_BYTES

/**
 * Reads the file as the user picked. What was sent may have been the file as UTF-8 instead, and
 * only its answer would have said that it was written: read as picked it would look like something
 * others wrote.
 */
export async function readNow(
  e: Entry,
  editing: boolean,
  known?: string,
): Promise<EditText | EditSame> {
  const { machine, path, picked } = e
  const r = await readEdit(machine, path, { encoding: picked ?? undefined, known, editing })
  if (r.same || picked === null || e.sents.length === 0 || ownOf(e, textOf(r.text))) return r
  const converted = await readEdit(machine, path, { encoding: 'utf-8', editing })
  if (converted.same || !ownOf(e, textOf(converted.text))) return r
  e.picked = null
  return converted
}

/** What this page shows or sent that is `text`, and what leads from it to what is shown. */
function ownOf(e: Entry, text: Text): { doc: Text; rest: ChangeSet } | null {
  if (e.doc.state === null) return null
  const { doc } = e.doc.state
  if (doc.eq(text)) return { doc, rest: ChangeSet.empty(doc.length) }
  return e.sents.find((s) => s.doc.eq(text)) ?? null
}

export async function ask(e: Entry): Promise<void> {
  const { stat } = e
  e.stat = null
  e.ask = false
  const epoch = ++e.epoch
  e.asking = epoch
  const editing = isEditing(e)
  let answer: EditText | EditSame | null = null
  let error: unknown = null
  try {
    const whole = e.doc.state === null || e.readable === null
    answer = await readNow(e, editing, whole ? undefined : e.baseHash)
  } catch (x) {
    error = x
  }
  const lost = error !== null && (await isBlocked(e, error))
  if (e.asking === epoch) e.asking = null
  if (!isKept(e)) return
  if (lost) {
    // Not at once again: what is in the way must go first.
    e.ask = true
    return
  }
  answered(e)
  if (e.epoch !== epoch) {
    // Not by what the watch said before it: that may be older than what is known by now.
    e.ask = true
  } else if (answer !== null) {
    applied(e, answer)
  } else {
    // Typed in while it was read as a file nobody edits.
    if (!editing && isEditing(e) && codeOf(error) === 'TOO_BIG') return ask(e)
    refused(e, error)
    // Not when it was not found: the watch saying that it is there is news then.
    if (stat !== null && !e.gone) e.known = statKey(stat)
  }
  resume(e)
  look(e)
}

/** What the core read is what the disk has now. */
export function applied(e: Entry, r: EditText | EditSame): void {
  const { draft } = e
  e.draft = null
  if (draft !== null && r.hash === draft.baseHash && !r.same) showDraft(e, textOf(r.text), draft)
  if (e.gone) e.attempt = null
  e.gone = false
  e.unread = null
  e.size = r.size
  e.known = statKey(r)
  if (r.same || (r.hash === e.baseHash && e.doc.state !== null)) {
    if (!r.same) e.readable = r.readable
    e.theirs = null
    e.attempt = null
    // Nothing sent is there, but it may still be written: forgotten only when the disk has what
    // is shown.
    forgetUndone(e)
    if (!unsaved(e)) setAccess(e, r)
  } else if (!unsaved(e)) {
    take(e, r)
  } else if (takeOwn(e, r)) {
    // Saved after all.
  } else if (hasNoWords(e)) {
    // Only something sent before was in doubt, and it is not there: there is nothing to decide.
    take(e, r)
  } else {
    // What was sent can no longer be written once the disk has other content than it was made to.
    // With the content the user decided about still there, `keepMine` may yet be.
    if (r.hash !== e.theirs) e.sents = []
    e.theirs = r.hash
  }
  refresh(e)
}

/** Whether what the disk has is what this page sent or shows: then it was saved. */
export function takeOwn(e: Entry, r: EditText): boolean {
  const own = ownOf(e, textOf(r.text))
  if (own === null) return false
  rebase(e, own.doc, own.rest, r.hash)
  takeFormat(e, r)
  return true
}

export function takeFormat(e: Entry, r: EditText): void {
  e.bom = r.bom
  e.readable = r.readable
  e.doc.encoding = r.encoding
  e.doc.eol = r.eol
}

/** Shows what is on the disk in place of what was shown. */
export function take(e: Entry, r: EditText): void {
  e.gone = false
  setContent(e, textOf(r.text), r.hash)
  takeFormat(e, r)
  e.doc.phase = 'ready'
  setAccess(e, r)
}

function setAccess(e: Entry, r: EditText | EditSame): void {
  if (r.lock !== null) e.doc.readonly = r.lock
  else if (!r.writable) e.doc.readonly = 'denied'
  else e.doc.readonly = e.readable ? null : 'unreadable'
}

/**
 * Whether the request did not get to the file: nothing is known of it then, and it goes on once
 * what is in the way is gone. Locked or signed out is not a failure to tell of.
 */
export async function isBlocked(e: Entry, error: unknown): Promise<boolean> {
  if (error instanceof ApiError && (error.code === 'LOCKED' || error.status === 401)) {
    holdBack()
    return true
  }
  return wasLost(e, error)
}

/** What a read that failed says of the file; `chosen`: it was for something the user chose. */
export function refused(e: Entry, error: unknown, chosen = false): void {
  forgetUndone(e)
  const code = codeOf(error)
  if (code === 'FILE_NOT_FOUND' && e.doc.state !== null) return wentAway(e)
  if (unsaved(e)) {
    const notice = failureOf(error)
    if (chosen) {
      e.attempt = notice
    } else {
      e.unread = notice
      e.unreadAt = e.doc.state!.doc
    }
    refresh(e)
    return
  }
  const phase = code === 'TOO_BIG' ? 'too-big' : code === 'NOT_TEXT' ? 'not-text' : 'failed'
  clearContent(e, phase)
  e.doc.readonly = null
  e.size = 0
  e.known = null
  refresh(e)
}

/** What was sent and then undone is no unsaved word once the disk is known not to have it. */
function forgetUndone(e: Entry): void {
  if (e.changes.empty) e.sents = []
}

const REASONS = ['IN_USE', 'PERMISSION_DENIED', 'DISK_FULL']

export function failureOf(error: unknown): Notice {
  const code = codeOf(error)
  return { kind: 'failed', detail: code !== null && REASONS.includes(code) ? code : 'FAILED' }
}

/** The machine can be asked (again): what waited for it goes on. */
export function recover(e: Entry): void {
  // What is unsaved is compared with the disk first: anything may have happened meanwhile.
  if (e.doc.phase === 'loading' || unsaved(e)) e.ask = true
  // Not when only the Hub came back, with the machine still away.
  else if (!e.ask && reachOf(e.machine) === 'ok') answered(e)
  look(e, true)
}

/** Its Hub cannot edit files: the views show it as they did before there was editing. */
export function cannotEdit(e: Entry, hasDraft = e.draft !== null): void {
  // A draft stays where it is kept, for when the Hub is updated.
  e.heldBack ||= hasDraft
  e.draft = null
  e.told = null
  clearContent(e, 'ready')
  e.touched = false
  e.doc.status = null
  e.doc.readonly = 'outdated'
  refresh(e)
}

export function reload(e: Entry): void {
  e.doc.phase = 'loading'
  e.doc.readonly = null
  recover(e)
}
