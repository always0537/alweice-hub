import { historyField } from '@codemirror/commands'
import { ChangeSet, EditorState } from '@codemirror/state'
import { markRaw } from 'vue'
import type { MachineId } from '../../api'
import { pathKey } from '../path'
import type { Draft } from './draftHooks'
import { handOver, keepDraft, leaveBehind, takeBack, writeNow } from './drafts'
import { drop, type EditDoc, hold, openEdit, openInTabs, release, restoreEdit } from './edits'
import { draftOf, editHistory, type Entry, findEntry, isKept, unsaved } from './entry'
import { reachOf } from './reach'

export interface PackedEdit {
  draft: Draft
  history: unknown | null
  touched: boolean
}

export interface HeldEdit {
  pack(): PackedEdit | null
  moved(path: string): void
  keep(): void
  forget(): void
}

const FIELDS = { history: historyField }

function packOf(e: Entry): PackedEdit | null {
  const { doc } = e
  if (doc.phase !== 'ready' || doc.state === null || e.draft !== null || e.heldBack) return null
  // The spread makes plain values of the getters.
  return { draft: { ...draftOf(e) }, history: doc.state.toJSON(FIELDS), touched: e.touched }
}

export function holdEdit(m: MachineId, path: string): HeldEdit {
  const e = findEntry(m, path)
  if (e) hold(e)
  handOver(m, e?.path ?? path)
  let at = e?.path ?? path
  let packed: PackedEdit | null = null
  const keep = () => {
    takeBack(m, at)
    if (e && isKept(e)) release(e)
  }
  return {
    pack: () => (packed = e && isKept(e) ? packOf(e) : null),
    moved: (to) => void (at = to),
    keep,
    forget() {
      if (openInTabs().has(pathKey(m, at))) return keep()
      if (packed === null) leaveBehind(m, at)
      if (e && isKept(e)) drop(e, packed === null)
    },
  }
}

export function mayHaveWords(m: MachineId, path: string): boolean {
  const e = findEntry(m, path)
  return e !== null && (e.finding || e.draft !== null || e.heldBack || unsaved(e))
}

export const hasWords = (draft: Draft): boolean =>
  draft.sent !== null || !ChangeSet.fromJSON(draft.changes).empty

function fits(changes: unknown, base: string): boolean {
  try {
    return ChangeSet.fromJSON(changes).length === base.length
  } catch {
    return false
  }
}

export function readPackedEdit(x: unknown): PackedEdit | null {
  const { draft, history = null, touched } = (x ?? {}) as Record<string, unknown>
  if (typeof draft !== 'object' || draft === null) return null
  const d = draft as Record<string, unknown>
  const { base, baseHash, encoding, picked, bom, eol, changes, sent, at } = d
  if (typeof base !== 'string' || typeof baseHash !== 'string' || typeof encoding !== 'string') {
    return null
  }
  if (typeof picked !== 'boolean' || typeof bom !== 'boolean') return null
  if ((eol !== 'lf' && eol !== 'crlf') || !fits(changes, base)) return null
  return {
    draft: {
      base,
      baseHash,
      encoding,
      picked,
      bom,
      eol,
      changes,
      sent: fits(sent, base) ? sent : null,
      at: typeof at === 'number' ? at : Date.now(),
    },
    history,
    touched: touched !== false,
  }
}

export function restorePacked(m: MachineId, path: string, packed: PackedEdit): EditDoc {
  const { draft, touched } = packed
  if (findEntry(m, path)) return openEdit(m, path)
  if (reachOf(m) === 'outdated') {
    if (!hasWords(draft)) return openEdit(m, path)
    const doc = restoreEdit(m, path, draft)
    keepDraft(m, path, draft)
    return doc
  }
  const doc = restoreEdit(m, path, draft, { whole: true })
  writeNow(m, path)
  if (!touched) {
    findEntry(m, path)!.touched = false
    doc.status = null
  }
  const state = historyOf(packed)
  if (state !== null && doc.state?.doc.eq(state.doc)) doc.state = markRaw(state)
  return doc
}

function historyOf({ history }: PackedEdit): EditorState | null {
  if (history === null) return null
  try {
    return EditorState.fromJSON(history, { extensions: [editHistory] }, FIELDS)
  } catch {
    return null
  }
}
