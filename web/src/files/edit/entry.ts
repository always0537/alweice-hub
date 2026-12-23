// What is kept of each file open for editing (PRD-40): the `EditDoc` the views read, and beside it
// what only the exchange with the disk (disk.ts) needs. `base` is the content last known to be on
// the disk, `changes` what the user did to it since; the text shown is always the two together.
import { history } from '@codemirror/commands'
import { ChangeSet, EditorState, Text } from '@codemirror/state'
import { markRaw, shallowReactive, toRaw } from 'vue'
import type { MachineId } from '../../api'
import { session } from '../../session'
import type { StatItem } from '../api'
import { pathKey } from '../path'
import type { EditText, Eol } from './api'
import { spanOf } from './changes'
import { type Draft, draftHooks } from './draftHooks'
import { noticeOf, type Notice } from './notice'
import { hub, type Reach } from './reach'

export interface EditDoc {
  phase: 'loading' | 'ready' | 'too-big' | 'not-text' | 'failed'
  /** Why it cannot be edited. `outdated` (its Hub cannot edit): `ready` without a `state`. */
  readonly: null | 'outdated' | 'hub' | 'trash' | 'denied' | 'unreadable'
  /** Never made reactive in depth: replaced as a whole. */
  state: EditorState | null
  /** Goes up each time `state` was replaced by content that is not the user's edit. */
  rev: number
  encoding: string
  eol: Eol
  /** `null` until something was typed. */
  status: null | 'saving' | 'saved' | 'not-saved'
  notice: Notice | null
  /** There are unsaved words that are not going to be saved by themselves. */
  stuck: boolean
  /** While `changed`: the hash of what the disk has; it follows the disk. */
  theirsHash: string | null
  text(): string
  /** Every transaction of the editor, in order: the state after it, and its changes. */
  update(state: EditorState, changes: ChangeSet): void
  /** Saves now; `true` once what was typed until now is on the disk. */
  flush(): Promise<boolean>
  /** What the disk has; both empty when it could not be read. */
  theirs(): Promise<{ text: string; hash: string }>
  /**
   * Writes what is shown over content `seen`, the one the user decided about. `stale`: the disk
   * has other content by now, and it was left alone.
   */
  keepMine(seen: string): Promise<'saved' | 'stale' | 'failed'>
  /** Shows what the disk has; what was typed is gone. */
  useTheirs(): Promise<void>
  saveAgain(): Promise<void>
  /** Reads again a file that could not be read, saves again what could not be saved. */
  retry(): Promise<void>
  /** Saves the whole file as UTF-8 from now on. */
  convertToUtf8(): Promise<void>
  /** Reads the file again as `encoding`; does nothing while `stuck`. */
  reopenWith(encoding: string): Promise<void>
  /** Goes back to the content last known to be on the disk. */
  discard(): void
}

/** A text sent to be saved, until it is known whether it was. */
export interface Sent {
  doc: Text
  /** From the entry's `base` to `doc`. */
  changes: ChangeSet
  /** From `doc` to the text shown. */
  rest: ChangeSet
  /** What others wrote and this goes over, as the user chose; `null` when it goes over `base`. */
  over: EditText | null
}

export interface Entry {
  machine: MachineId
  path: string
  doc: EditDoc
  base: Text
  baseHash: string
  bom: boolean
  /** `null`: not known, as another window did not say; it is told with the whole text only. */
  readable: boolean | null
  changes: ChangeSet
  /** Oldest first. More than one when an answer did not come: any of them may be on the disk. */
  sents: Sent[]
  /** The save on its way, and what follows from its answer. Never rejects. */
  running: Promise<void> | null
  /** Runs while the user is typing. */
  timer: ReturnType<typeof setTimeout> | undefined
  /** Why the last save failed, until one works. */
  failure: Notice | null
  /** Why the last read failed, until one works. */
  unread: Notice | null
  /** The text there was when it did. */
  unreadAt: Text | null
  /** Why the user's choice about a file deleted or changed could not be written. */
  attempt: Notice | null
  /** The hash of what others wrote, until the user chose what to do about it. */
  theirs: string | null
  /**
   * What discarding went back to, while something sent before may still be on the disk: as long as
   * this is what shows, the user has no words of their own in it.
   */
  discarded: Text | null
  /** The text refused as changed although nobody had changed the file: tried again only once. */
  refusedAt: Text | null
  /** The text that failed: only another one is tried again by itself. */
  failedAt: Text | null
  /** The encoding the user picked; a guessed one is not kept, so that it is guessed again. */
  picked: string | null
  touched: boolean
  /** It had content before: the next one is a new `rev`. */
  shown: boolean
  /** The size of the content last read or saved, in bytes. */
  size: number
  /** The `statKey` of the disk as last read or saved. */
  known: string | null
  /** What the watch last said and nothing dealt with yet. */
  stat: StatItem | null
  gone: boolean
  /** Its machine did not answer the last request, or is not connected. */
  away: 'offline' | 'incompatible' | null
  /** The browser can keep its unsaved words. */
  kept: boolean
  /** Whether there is a draft is being asked: nothing is read before that is known. */
  finding: boolean
  /** A draft without its base, until the disk was read. */
  draft: Draft | null
  /** There is a draft its Hub cannot take: it stays where it is kept until it can. */
  heldBack: boolean
  /** Settles once it is known whether there is a draft. */
  found: Promise<void>
  /** What the draft hooks were last told of; `null`: there is no draft. */
  told: unknown[] | null
  /** A tab showed it: it is forgotten once none does. */
  inTab: boolean
  /**
   * Its tab is being handed to another window (handoff.ts): nothing is asked or saved, and it is
   * neither forgotten nor its draft cleared, until that is settled.
   */
  held: boolean
  /** To be read as soon as that can be. */
  ask: boolean
  /** The `epoch` of the newest read on its way. An older one, overtaken, starts none again. */
  asking: number | null
  /** Goes up when a read on its way is of no use any more. */
  epoch: number
  reach: Reach
  stopWatch: () => void
}

/**
 * What the state is made with. An editor that replaces the configuration must keep it, or the
 * undo history is gone.
 */
export const editHistory = history()

/** Every file open for editing, by `pathKey`. */
export const entries = shallowReactive(new Map<string, Entry>())

/**
 * The entry of a file. A path's key can change once the machine's OS is known (Windows ignores
 * case), also while locked: an entry found under its old key moves.
 */
export function findEntry(m: MachineId, path: string): Entry | null {
  const key = pathKey(m, path)
  const raw = toRaw(entries)
  const found = raw.get(key)
  if (found) return found
  for (const [old, e] of raw) {
    if (pathKey(e.machine, e.path) !== key) continue
    // Not through the reactive map: a view may be asking, and no file came or went.
    raw.delete(old)
    raw.set(key, e)
    return e
  }
  return null
}

/** Whether `e` was not dropped meanwhile. */
export const isKept = (e: Entry) => findEntry(e.machine, e.path) === e

// The text has only `\n` (the core sees to it), so its lines are what CodeMirror counts.
export const textOf = (text: string): Text => Text.of(text.split('\n'))

export const statKey = (s: { kind?: string; size?: number; mtime?: number }) =>
  s.kind === undefined || s.kind === 'file' ? `${s.size}:${s.mtime}` : 'gone'

/** There are words that are not known to be on the disk. */
export const unsaved = (e: Entry) => !e.changes.empty || e.sents.length > 0

/** Nothing shown is the user's own: what is unsaved only takes discarded words out again. */
export const hasNoWords = (e: Entry) =>
  e.changes.empty || (e.discarded !== null && e.doc.state!.doc.eq(e.discarded))

export function refresh(e: Entry): void {
  const { doc } = e
  const waiting = unsaved(e)
  if (!waiting) {
    // They were about words that are gone: the next ones were not tried yet.
    e.failure = null
    e.attempt = null
    e.discarded = null
  }
  const notice = noticeOf({
    unsaved: waiting,
    notKept: !e.kept,
    // With nothing unsaved it only matters when the whole page cannot go on.
    noHub: hub.down && (waiting || session.phase === 'unreachable'),
    away: e.away,
    deleted: e.gone,
    changed: e.theirs !== null,
    attempt: e.attempt,
    failure: e.failure,
    unread: e.unread,
  })
  // The same notice is not set again: the views would draw it again.
  if (JSON.stringify(notice) !== JSON.stringify(doc.notice)) doc.notice = notice
  doc.theirsHash = waiting ? e.theirs : null
  // Words kept without what they were typed into show only once that was read. While nothing can
  // be read, or it could not be, they need the user as much as those that show.
  const hidden =
    e.heldBack ||
    (e.draft !== null && (hub.down || e.away !== null || doc.phase !== 'loading'))
  doc.stuck = hidden || (waiting && notice !== null)
  if (e.touched) doc.status = !waiting ? 'saved' : notice ? 'not-saved' : 'saving'
  tellDraft(e, waiting)
}

/** Tells the draft hooks when the unsaved words, or what they are based on, changed. */
function tellDraft(e: Entry, waiting: boolean): void {
  if (!waiting) {
    // One still waiting for the disk is not settled yet.
    if (e.told === null || e.draft !== null || e.held) return
    e.told = null
    draftHooks()?.cleared(e.machine, e.path)
    return
  }
  const now = [e.changes, e.sents.at(-1), e.base, e.baseHash, e.doc.encoding, e.picked]
  if (e.told !== null && now.every((x, i) => x === e.told![i])) return
  e.told = now
  draftHooks()?.changed(e.machine, e.path, () => draftOf(e))
}

const sentJson = new WeakMap<ChangeSet, unknown>()

/** The same object for the same changes, so that a new `sent` is told without comparing it. */
function sentOf(changes: ChangeSet): unknown {
  if (!sentJson.has(changes)) sentJson.set(changes, changes.toJSON())
  return sentJson.get(changes)
}

/** Asked for at every key: the texts, which may be long, are made only when they are read. */
export function draftOf(e: Entry): Draft {
  const { base, changes } = e
  const sent = e.sents.at(-1)
  return {
    get base() {
      return base.toString()
    },
    baseHash: e.baseHash,
    encoding: e.doc.encoding,
    picked: e.picked !== null,
    bom: e.bom,
    eol: e.doc.eol,
    get changes() {
      return changes.toJSON()
    },
    sent: sent ? sentOf(sent.changes) : null,
    at: Date.now(),
  }
}

/**
 * Shows the words of draft `d` on top of `base`, the content they were typed into. `false` when
 * they do not fit it.
 */
export function showDraft(e: Entry, base: Text, d: Draft): boolean {
  let changes: ChangeSet
  let doc: Text
  let sent: Sent | null = null
  try {
    changes = ChangeSet.fromJSON(d.changes)
    doc = changes.apply(base)
    if (d.sent !== null) {
      const made = ChangeSet.fromJSON(d.sent)
      const text = made.apply(base)
      sent = { changes: made, doc: text, rest: spanOf(text, doc), over: null }
    }
  } catch {
    return false
  }
  e.epoch++
  e.base = base
  e.baseHash = d.baseHash
  settled(e)
  showText(e, doc)
  e.changes = changes
  e.sents = sent ? [sent] : []
  dropUndone(e)
  e.bom = d.bom
  e.doc.encoding = d.encoding
  e.doc.eol = d.eol
  e.doc.phase = 'ready'
  return true
}

export function addChanges(e: Entry, state: EditorState, changes: ChangeSet): void {
  e.changes = e.changes.compose(changes)
  for (const s of e.sents) s.rest = s.rest.compose(changes)
  e.doc.state = markRaw(state)
  e.touched = true
  dropUndone(e)
}

/** Typed and taken back: nothing of it is left, though the changes may say so (`a` for `a`). */
function dropUndone(e: Entry): void {
  const { doc } = e.doc.state!
  if (!e.changes.empty && doc.eq(e.base)) e.changes = ChangeSet.empty(doc.length)
}

/**
 * `text`, which the user's own changes led to, is on the disk with hash `hash`; `rest` leads from
 * it to the text shown, which stays, with its undo history.
 */
export function rebase(e: Entry, text: Text, rest: ChangeSet, hash: string): void {
  e.epoch++
  e.base = text
  e.baseHash = hash
  e.changes = rest
  settled(e)
  dropUndone(e)
}

/** Nothing of what went wrong before holds for the content there is now. */
function settled(e: Entry): void {
  e.sents = []
  e.failure = null
  e.unread = null
  e.attempt = null
  e.theirs = null
}

/** Shows `text`, on the disk with hash `hash`; nothing of what was there can be undone to. */
export function setContent(e: Entry, text: Text, hash: string): void {
  e.epoch++
  e.base = text
  e.baseHash = hash
  e.changes = ChangeSet.empty(text.length)
  settled(e)
  showText(e, text)
}

export function showText(e: Entry, text: Text): void {
  if (e.shown) e.doc.rev++
  e.shown = true
  e.doc.state = markRaw(EditorState.create({ doc: text, extensions: [editHistory] }))
}

export function clearContent(e: Entry, phase: EditDoc['phase']): void {
  e.epoch++
  e.base = Text.empty
  e.baseHash = ''
  e.changes = ChangeSet.empty(0)
  settled(e)
  if (e.doc.state !== null) e.doc.rev++
  e.shown = false
  e.doc.state = null
  e.doc.phase = phase
}
