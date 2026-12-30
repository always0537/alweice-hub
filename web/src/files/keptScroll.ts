import type { MachineId } from '../api'
import { allPanes, MAIN, type Pane, type PaneId } from './panes'
import { pathKey } from './path'
import { pinned } from './pin'
import { folderOf } from './tree'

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
      counts.set(key, Math.max(counts.get(key) ?? 0, state.entries.length))
    }
    loaded.set(pane.id, counts)
  }
}

export function loadedBefore(pane: Pane, key: string): number {
  return loaded.get(pane.id)?.get(key) ?? 0
}

export function forgetLoaded(pane: Pane): void {
  loaded.delete(pane.id)
}

export function forgetLoadedOutside(pane: Pane): void {
  const counts = loaded.get(pane.id)
  if (!counts) return
  const open = new Set(foldersOf(pane).map((f) => f.key))
  for (const key of [...counts.keys()]) if (!open.has(key)) counts.delete(key)
}
