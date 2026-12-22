// Where keeping unsaved words in the browser attaches to the editing state (PRD-40): the editing
// state says what there is to keep and asks for it back; it does not know how it is kept.
import type { MachineId } from '../../api'
import { findEntry, refresh } from './entry'

export { restoreEdit } from './edits'

export interface Draft {
  /** The whole text last known to be on the disk; `null` when it was too large to keep. */
  base: string | null
  baseHash: string
  encoding: string
  /** The user picked `encoding`. */
  picked: boolean
  bom: boolean
  eol: 'lf' | 'crlf'
  /** `ChangeSet.toJSON()`: from `base` to what is shown. */
  changes: unknown
  /** `ChangeSet.toJSON()`: from `base` to what was sent to be saved, while that is not answered. */
  sent: unknown | null
  /** `Date.now()`. */
  at: number
}

export interface DraftHooks {
  /** Asked before a file is read: with a draft, the file starts from it. Never rejects. */
  find(m: MachineId, path: string): Promise<Draft | null>
  /** Something about the unsaved words changed; called each time, `now` gives them as they are. */
  changed(m: MachineId, path: string, now: () => Draft): void
  /** Nothing is unsaved any more, or the file was closed. */
  cleared(m: MachineId, path: string): void
  /** The file has another path (renamed or moved in the Hub). */
  moved(m: MachineId, from: string, to: string): void
}

let hooks: DraftHooks | null = null

/** `null`: no drafts are kept. */
export function setDraftHooks(h: DraftHooks | null): void {
  hooks = h
}
export const draftHooks = () => hooks

/** Whether the browser can keep the unsaved words of a file. */
export function setKept(m: MachineId, path: string, kept: boolean): void {
  const e = findEntry(m, path)
  if (!e) return
  e.kept = kept
  refresh(e)
}
