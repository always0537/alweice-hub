// What is kept of each file open for editing (PRD-40): the `EditDoc` the views read, and beside it
// what only the exchange with the disk (disk.ts) needs. `base` is the content last known to be on
// the disk, `changes` what the user did to it since; the text shown is always the two together.
import { history } from '@codemirror/commands'
import { ChangeSet, EditorState, Text } from '@codemirror/state'
import { markRaw, shallowReactive, toRaw } from 'vue'
import type { MachineId } from '../../api'
import type { StatItem } from '../api'
import { pathKey } from '../path'
import type { Eol } from './api'
import type { Notice } from './notice'
import type { Reach } from './reach'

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
  text(): string
  /** Every transaction of the editor, in order: the state after it, and its changes. */
  update(state: EditorState, changes: ChangeSet): void
  /** Reads again a file that could not be read. */
  retry(): Promise<void>
}

export interface Entry {
  machine: MachineId
  path: string
  doc: EditDoc
  base: Text
  baseHash: string
  bom: boolean
  readable: boolean
  changes: ChangeSet
  /** The encoding the user picked; a guessed one is not kept, so that it is guessed again. */
  picked: string | null
  /** Something was typed since it was opened. */
  touched: boolean
  /** It had content before: the next one is a new `rev`. */
  shown: boolean
  /** The size of the content last read or saved, in bytes. */
  size: number
  /** The `statKey` of the disk as last read or saved. */
  known: string | null
  /** What the watch last said and nothing dealt with yet. */
  stat: StatItem | null
  /** The file is not there. */
  gone: boolean
  /** To be read as soon as that can be. */
  ask: boolean
  /** A read is on its way. */
  asking: boolean
  /** Goes up when a read on its way is of no use any more. */
  epoch: number
  reach: Reach
  stopWatch: () => void
}

/** What the state is made with. An editor that replaces the configuration must keep it, or the
 *  undo history is gone. */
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
export const unsaved = (e: Entry) => !e.changes.empty

/** Shows `text`, on the disk with hash `hash`; nothing of what was there can be undone to. */
export function setContent(e: Entry, text: Text, hash: string): void {
  e.epoch++
  e.base = text
  e.baseHash = hash
  e.changes = ChangeSet.empty(text.length)
  showText(e, text)
}

export function showText(e: Entry, text: Text): void {
  if (e.shown) e.doc.rev++
  e.shown = true
  e.doc.state = markRaw(EditorState.create({ doc: text, extensions: [editHistory] }))
}

/** Shows no text (the file cannot be shown any more). */
export function clearContent(e: Entry, phase: EditDoc['phase']): void {
  e.epoch++
  e.base = Text.empty
  e.baseHash = ''
  e.changes = ChangeSet.empty(0)
  if (e.doc.state !== null) e.doc.rev++
  e.shown = false
  e.doc.state = null
  e.doc.phase = phase
}
