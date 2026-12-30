import type { MachineId } from '../../api'
import { findEntry, refresh } from './entry'

export { restoreEdit } from './edits'

export interface Draft {
  base: string | null
  baseHash: string
  encoding: string
  picked: boolean
  bom: boolean
  eol: 'lf' | 'crlf'
  changes: unknown
  sent: unknown | null
  at: number
}

export interface DraftHooks {
  find(m: MachineId, path: string): Promise<Draft | null>
  changed(m: MachineId, path: string, now: () => Draft): void
  cleared(m: MachineId, path: string): void
  moved(m: MachineId, from: string, to: string): void
}

let hooks: DraftHooks | null = null

export function setDraftHooks(h: DraftHooks | null): void {
  hooks = h
}
export const draftHooks = () => hooks

export function setKept(m: MachineId, path: string, kept: boolean): void {
  const e = findEntry(m, path)
  if (!e) return
  e.kept = kept
  refresh(e)
}
