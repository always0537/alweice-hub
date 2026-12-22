// Keeping an edited file and the disk together (PRD-40). The watch only says that a file may have
// changed; whether it did is asked of the core, which compares hashes. A read gives way: when
// something newer happened to the entry while it was on its way (`epoch`), its answer is dropped
// and the file is read again if there is still a reason to.
import { ApiError } from '../../api'
import { type EditSame, type EditText, readEdit } from './api'
import {
  clearContent,
  type Entry,
  isKept,
  setContent,
  statKey,
  textOf,
  unsaved,
} from './entry'
import { reachOf } from './reach'

/** The largest file the core opens for editing; one being edited may have grown past it. */
const OPEN_BYTES = 10 * 1024 * 1024

const canAsk = (e: Entry) => reachOf(e.machine) === 'ok'

/** Works out what the views read of the entry's state. */
function refresh(e: Entry): void {
  const { doc } = e
  if (e.touched) doc.status = unsaved(e) ? 'saving' : 'saved'
}

/** Reads the file if there is a reason to and nothing is in the way. */
export function look(e: Entry): void {
  if (!isKept(e) || e.asking || !canAsk(e)) return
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

async function ask(e: Entry): Promise<void> {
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
  look(e)
}

/** What the core read is what the disk has now. */
function applied(e: Entry, r: EditText | EditSame): void {
  e.gone = false
  e.size = r.size
  e.known = statKey(r)
  if (!unsaved(e)) {
    if (r.same) setAccess(e, r)
    else take(e, r)
  }
  refresh(e)
}

/** Shows what is on the disk in place of what was shown. */
function take(e: Entry, r: EditText): void {
  setContent(e, textOf(r.text), r.hash)
  e.bom = r.bom
  e.readable = r.readable
  e.doc.encoding = r.encoding
  e.doc.eol = r.eol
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
