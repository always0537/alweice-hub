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

const OPEN_BYTES = 10 * 1024 * 1024

export const canAsk = (e: Entry) =>
  !lockState.locked && !hub.down && !hub.held && reachOf(e.machine) === 'ok'

export function look(e: Entry, again = false): void {
  if (!isKept(e) || e.held || e.finding || e.running) return
  if (e.reach === 'outdated') {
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
  e.epoch++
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

export const isEditing = (e: Entry) =>
  unsaved(e) || e.draft !== null || e.size > OPEN_BYTES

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
    e.ask = true
    return
  }
  answered(e)
  if (e.epoch !== epoch) {
    e.ask = true
  } else if (answer !== null) {
    applied(e, answer)
  } else {
    if (!editing && isEditing(e) && codeOf(error) === 'TOO_BIG') return ask(e)
    refused(e, error)
    if (stat !== null && !e.gone) e.known = statKey(stat)
  }
  resume(e)
  look(e)
}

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
    forgetUndone(e)
    if (!unsaved(e)) setAccess(e, r)
  } else if (!unsaved(e)) {
    take(e, r)
  } else if (takeOwn(e, r)) {
  } else if (hasNoWords(e)) {
    take(e, r)
  } else {
    if (r.hash !== e.theirs) e.sents = []
    e.theirs = r.hash
  }
  refresh(e)
}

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

export async function isBlocked(e: Entry, error: unknown): Promise<boolean> {
  if (error instanceof ApiError && (error.code === 'LOCKED' || error.status === 401)) {
    holdBack()
    return true
  }
  return wasLost(e, error)
}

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

function forgetUndone(e: Entry): void {
  if (e.changes.empty) e.sents = []
}

const REASONS = ['IN_USE', 'PERMISSION_DENIED', 'DISK_FULL']

export function failureOf(error: unknown): Notice {
  const code = codeOf(error)
  return { kind: 'failed', detail: code !== null && REASONS.includes(code) ? code : 'FAILED' }
}

export function recover(e: Entry): void {
  if (e.doc.phase === 'loading' || unsaved(e)) e.ask = true
  else if (!e.ask && reachOf(e.machine) === 'ok') answered(e)
  look(e, true)
}

export function cannotEdit(e: Entry, hasDraft = e.draft !== null): void {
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
