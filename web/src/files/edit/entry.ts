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
  readonly: null | 'outdated' | 'hub' | 'trash' | 'denied' | 'unreadable'
  state: EditorState | null
  rev: number
  encoding: string
  eol: Eol
  status: null | 'saving' | 'saved' | 'not-saved'
  notice: Notice | null
  stuck: boolean
  theirsHash: string | null
  text(): string
  update(state: EditorState, changes: ChangeSet): void
  flush(): Promise<boolean>
  theirs(): Promise<{ text: string; hash: string }>
  keepMine(seen: string): Promise<'saved' | 'stale' | 'failed'>
  useTheirs(): Promise<void>
  saveAgain(): Promise<void>
  retry(): Promise<void>
  convertToUtf8(): Promise<void>
  reopenWith(encoding: string): Promise<void>
  discard(): void
}

export interface Sent {
  doc: Text
  changes: ChangeSet
  rest: ChangeSet
  over: EditText | null
}

export interface Entry {
  machine: MachineId
  path: string
  doc: EditDoc
  base: Text
  baseHash: string
  bom: boolean
  readable: boolean | null
  changes: ChangeSet
  sents: Sent[]
  running: Promise<void> | null
  timer: ReturnType<typeof setTimeout> | undefined
  failure: Notice | null
  unread: Notice | null
  unreadAt: Text | null
  attempt: Notice | null
  theirs: string | null
  discarded: Text | null
  refusedAt: Text | null
  failedAt: Text | null
  picked: string | null
  touched: boolean
  shown: boolean
  size: number
  known: string | null
  stat: StatItem | null
  gone: boolean
  away: 'offline' | 'incompatible' | null
  kept: boolean
  finding: boolean
  draft: Draft | null
  heldBack: boolean
  found: Promise<void>
  told: unknown[] | null
  inTab: boolean
  held: boolean
  ask: boolean
  asking: number | null
  epoch: number
  reach: Reach
  stopWatch: () => void
}

/** An editor that replaces the configuration must keep this one, or the undo history is gone. */
export const editHistory = history()

export const entries = shallowReactive(new Map<string, Entry>())

export function findEntry(m: MachineId, path: string): Entry | null {
  const key = pathKey(m, path)
  const raw = toRaw(entries)
  const found = raw.get(key)
  if (found) return found
  for (const [old, e] of raw) {
    if (pathKey(e.machine, e.path) !== key) continue
    // Not through the reactive map: a view may be reading it while it is drawn.
    raw.delete(old)
    raw.set(key, e)
    return e
  }
  return null
}

export const isKept = (e: Entry) => findEntry(e.machine, e.path) === e

export const textOf = (text: string): Text => Text.of(text.split('\n'))

export const statKey = (s: { kind?: string; size?: number; mtime?: number }) =>
  s.kind === undefined || s.kind === 'file' ? `${s.size}:${s.mtime}` : 'gone'

export const unsaved = (e: Entry) => !e.changes.empty || e.sents.length > 0

export const hasNoWords = (e: Entry) =>
  e.changes.empty || (e.discarded !== null && e.doc.state!.doc.eq(e.discarded))

export function refresh(e: Entry): void {
  const { doc } = e
  const waiting = unsaved(e)
  if (!waiting) {
    e.failure = null
    e.attempt = null
    e.discarded = null
  }
  const notice = noticeOf({
    unsaved: waiting,
    notKept: !e.kept,
    noHub: hub.down && (waiting || session.phase === 'unreachable'),
    away: e.away,
    deleted: e.gone,
    changed: e.theirs !== null,
    attempt: e.attempt,
    failure: e.failure,
    unread: e.unread,
  })
  if (JSON.stringify(notice) !== JSON.stringify(doc.notice)) doc.notice = notice
  doc.theirsHash = waiting ? e.theirs : null
  const hidden =
    e.heldBack ||
    (e.draft !== null && (hub.down || e.away !== null || doc.phase !== 'loading'))
  doc.stuck = hidden || (waiting && notice !== null)
  if (e.touched) doc.status = !waiting ? 'saved' : notice ? 'not-saved' : 'saving'
  tellDraft(e, waiting)
}

function tellDraft(e: Entry, waiting: boolean): void {
  if (!waiting) {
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

function sentOf(changes: ChangeSet): unknown {
  if (!sentJson.has(changes)) sentJson.set(changes, changes.toJSON())
  return sentJson.get(changes)
}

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

/** Typed and taken back, `changes` is not empty though the text is the same (`a` for `a`). */
function dropUndone(e: Entry): void {
  const { doc } = e.doc.state!
  if (!e.changes.empty && doc.eq(e.base)) e.changes = ChangeSet.empty(doc.length)
}

export function rebase(e: Entry, text: Text, rest: ChangeSet, hash: string): void {
  e.epoch++
  e.base = text
  e.baseHash = hash
  e.changes = rest
  settled(e)
  dropUndone(e)
}

function settled(e: Entry): void {
  e.sents = []
  e.failure = null
  e.unread = null
  e.attempt = null
  e.theirs = null
}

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
