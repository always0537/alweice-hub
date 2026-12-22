// The editing state of a file whose tab goes to another window (PRD-42): taken out of this one as
// plain data, made again in the other. In between nobody edits it: here it is held, neither saved
// nor forgotten, until the other window says that it has it, or it is put back.
import { historyField } from '@codemirror/commands'
import { ChangeSet, EditorState } from '@codemirror/state'
import { markRaw } from 'vue'
import type { MachineId } from '../../api'
import { pathKey } from '../path'
import type { Draft } from './draftHooks'
import { handOver, keepDraft, leaveBehind, takeBack, writeNow } from './drafts'
import { drop, type EditDoc, hold, openEdit, openInTabs, release, restoreEdit } from './edits'
import { draftOf, editHistory, type Entry, findEntry, isKept } from './entry'
import { reachOf } from './reach'

export interface PackedEdit {
  draft: Draft
  /** `EditorState.toJSON` with the undo history. */
  history: unknown | null
  /** Something was typed since it was opened. */
  touched: boolean
}

export interface HeldEdit {
  /** `null` when there is no text to hand over: the other window opens the file as any other. */
  pack(): PackedEdit | null
  /** It stays in this window, and goes on. */
  keep(): void
  /** The other window has it: with its words when the last `pack` gave them, else they wait there. */
  forget(): void
}

const FIELDS = { history: historyField }

function packOf(e: Entry): PackedEdit | null {
  const { doc } = e
  if (doc.phase !== 'ready' || doc.state === null || e.draft !== null || e.heldBack) return null
  // Spread, what `draftOf` works out only when asked is a value.
  return { draft: { ...draftOf(e) }, history: doc.state.toJSON(FIELDS), touched: e.touched }
}

/**
 * Holds the editing state of a file, also of one not opened yet: there may be words kept of it.
 * To be called before its tab is taken out. Ends with `keep` or `forget`.
 */
export function holdEdit(m: MachineId, path: string): HeldEdit {
  const e = findEntry(m, path)
  if (e) hold(e)
  handOver(m, e?.path ?? path)
  // Renamed meanwhile, it has another one.
  const at = () => e?.path ?? path
  let packed: PackedEdit | null = null
  const keep = () => {
    takeBack(m, at())
    if (e && isKept(e)) release(e)
  }
  return {
    pack: () => (packed = e && isKept(e) ? packOf(e) : null),
    keep,
    forget() {
      // Opened here again meanwhile: what was typed since is only here.
      if (openInTabs().has(pathKey(m, at()))) return keep()
      if (packed === null) leaveBehind(m, at())
      if (e && isKept(e)) drop(e, packed === null)
    },
  }
}

function hasWords(draft: Draft): boolean {
  try {
    return draft.sent !== null || !ChangeSet.fromJSON(draft.changes).empty
  } catch {
    return false
  }
}

/**
 * Makes the editing state of a file as another window packed it; one that is open here stays as it
 * is. What is unsaved is on its way to this window's own record before this returns.
 */
export function restorePacked(m: MachineId, path: string, packed: PackedEdit): EditDoc {
  const { draft, touched } = packed
  if (findEntry(m, path)) return openEdit(m, path)
  if (reachOf(m) === 'outdated') {
    // That window did not know yet that the Hub was replaced. The words wait until it can edit.
    if (!hasWords(draft)) return openEdit(m, path)
    const doc = restoreEdit(m, path, draft)
    keepDraft(m, path, draft)
    return doc
  }
  const doc = restoreEdit(m, path, draft)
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
  return EditorState.fromJSON(history, { extensions: [editHistory] }, FIELDS)
}
