// Keeping an edited file and the disk together (PRD-40). The watch only says that a file may have
// changed; whether it did is asked of the core, which compares hashes. A read gives way: when
// something newer happened to the entry while it was on its way (`epoch`), its answer is dropped
// and the file is read again if there is still a reason to.
import { ChangeSet } from '@codemirror/state'
import { ApiError } from '../../api'
import { lockState } from '../../lock'
import { type EditSame, type EditText, readEdit } from './api'
import {
  clearContent,
  type Entry,
  isKept,
  rebase,
  refresh,
  setContent,
  statKey,
  textOf,
  unsaved,
} from './entry'
import { reachOf } from './reach'
import { resume } from './save'

/** The largest file the core opens for editing; one being edited may have grown past it. */
const OPEN_BYTES = 10 * 1024 * 1024

/** Nothing is sent while locked, but what was typed is kept. */
export const canAsk = (e: Entry) => !lockState.locked && reachOf(e.machine) === 'ok'

/** Reads the file if there is a reason to and nothing is in the way. */
export function look(e: Entry): void {
  if (!isKept(e) || e.asking || e.running || !canAsk(e)) return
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

function wentAway(e: Entry): void {
  e.gone = true
  e.known = 'gone'
  refresh(e)
}

/** Asks what the disk has now and acts on it. */
export async function ask(e: Entry): Promise<void> {
  const { stat } = e
  e.stat = null
  e.ask = false
  e.asking = true
  const epoch = ++e.epoch
  let answer: EditText | EditSame | null = null
  let error: unknown = null
  try {
    answer = await readEdit(e.machine, e.path, {
      encoding: e.picked ?? undefined,
      known: e.doc.state === null ? undefined : e.baseHash,
      editing: unsaved(e) || e.size > OPEN_BYTES,
    })
  } catch (x) {
    error = x
  }
  e.asking = false
  if (!isKept(e)) return
  if (e.epoch !== epoch) {
    if (stat === null) e.ask = true
    else e.stat ??= stat
  } else if (answer !== null) {
    applied(e, answer)
  } else {
    refused(e, error)
    // Not at once again: what is in the way must go first.
    if (e.ask) return
    if (stat !== null) e.known = statKey(stat)
  }
  resume(e)
  look(e)
}

/** What the core read is what the disk has now. */
function applied(e: Entry, r: EditText | EditSame): void {
  e.gone = false
  e.size = r.size
  e.known = statKey(r)
  if (r.same) {
    // None of what was sent is there; only one that nothing was typed after can be forgotten, as
    // the others may still be written.
    if (e.changes.empty) e.sents = []
    if (!unsaved(e)) setAccess(e, r)
  } else if (!unsaved(e)) {
    take(e, r)
  } else {
    takeOwn(e, r)
  }
  refresh(e)
}

/** Whether what the disk has is what this page sent or shows: then it was saved. */
function takeOwn(e: Entry, r: EditText): boolean {
  const theirs = textOf(r.text)
  const { doc } = e.doc.state!
  if (doc.eq(theirs)) {
    rebase(e, doc, ChangeSet.empty(doc.length), r.hash)
  } else {
    const sent = e.sents.find((s) => s.doc.eq(theirs))
    if (!sent) return false
    rebase(e, sent.doc, sent.rest, r.hash)
  }
  e.failure = null
  takeFormat(e, r)
  return true
}

function takeFormat(e: Entry, r: EditText): void {
  e.bom = r.bom
  e.readable = r.readable
  e.doc.encoding = r.encoding
  e.doc.eol = r.eol
}

/** Shows what is on the disk in place of what was shown. */
function take(e: Entry, r: EditText): void {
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

/** The request did not get to the file: nothing is known of it, and it is asked again later. */
const NOT_ASKED = ['MACHINE_OFFLINE', 'MACHINE_UNREACHABLE', 'MACHINE_INCOMPATIBLE', 'LOCKED']

function refused(e: Entry, error: unknown): void {
  const code = error instanceof ApiError ? error.code : null
  if (code === null || NOT_ASKED.includes(code)) {
    e.ask = true
    return
  }
  if (code === 'FILE_NOT_FOUND' && e.doc.state !== null) return wentAway(e)
  if (unsaved(e)) return
  const phase = code === 'TOO_BIG' ? 'too-big' : code === 'NOT_TEXT' ? 'not-text' : 'failed'
  clearContent(e, phase)
  e.doc.readonly = null
  e.size = 0
  e.known = null
}

/** The machine can be asked (again): what waited for it goes on. */
export function recover(e: Entry): void {
  if (e.doc.phase === 'loading') e.ask = true
  look(e)
}

/** Its Hub cannot edit files: the views show it as they did before there was editing. */
export function cannotEdit(e: Entry): void {
  clearContent(e, 'ready')
  e.doc.readonly = 'outdated'
}

export function reload(e: Entry): void {
  e.doc.phase = 'loading'
  e.doc.readonly = null
  recover(e)
}
