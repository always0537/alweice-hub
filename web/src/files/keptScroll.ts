// How far each file list is scrolled, across its tree being taken away (PRD-43 decisions 26, 39):
// which lists keep it, and how many items of each open folder were read when locking forgot the
// folders, so that the tree (FileTree) reads as many again before it goes back there. Only in
// memory, and only numbers by path: the names in a folder are gone while locked.
import type { MachineId } from '../api'
import { allPanes, MAIN, type Pane, type PaneId } from './panes'
import { pathKey } from './path'
import { pinned } from './pin'
import { folderOf } from './tree'

/** Whether `pane` comes back scrolled as it was; one that does not starts at the top. */
export function keepsScroll(pane: Pane): boolean {
  return pane.id !== MAIN || pinned.value
}

const loaded = new Map<PaneId, Map<string, number>>()

const foldersOf = ({ location: loc }: Pane): { key: string; path: string; m: MachineId }[] =>
  loc
    ? [loc.root, ...loc.expanded].map((path) => ({
        key: pathKey(loc.machine, path),
        path,
        m: loc.machine,
      }))
    : []

/** Notes how many items each list has read, before the folders are forgotten. */
export function noteLoaded(): void {
  for (const pane of allPanes()) {
    if (!keepsScroll(pane)) {
      loaded.delete(pane.id)
      continue
    }
    const counts = loaded.get(pane.id) ?? new Map<string, number>()
    for (const { key, path, m } of foldersOf(pane)) {
      const state = folderOf(m, path)
      if (state?.status !== 'ready') continue
      // More is still noted when the last way back was cut short by this lock.
      counts.set(key, Math.max(counts.get(key) ?? 0, state.entries.length))
    }
    loaded.set(pane.id, counts)
  }
}

/** How many items of folder `key` are to be read again for `pane`; 0 for as many as come. */
export function loadedBefore(pane: Pane, key: string): number {
  return loaded.get(pane.id)?.get(key) ?? 0
}

export function forgetLoaded(pane: Pane): void {
  loaded.delete(pane.id)
}

/** Forgets the folders `pane` no longer has open. */
export function forgetLoadedOutside(pane: Pane): void {
  const counts = loaded.get(pane.id)
  if (!counts) return
  const open = new Set(foldersOf(pane).map((f) => f.key))
  for (const key of [...counts.keys()]) if (!open.has(key)) counts.delete(key)
}
