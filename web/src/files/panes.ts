import { inject, type InjectionKey, provide, reactive, watch } from 'vue'
import type { MachineId } from '../api'
import { forgetLoaded, forgetLoadedOutside } from './keptScroll'
import {
  changeMain,
  copyLocation,
  isUnder,
  keepMain,
  type PanelLocation,
  panelReady,
  retargetRecords,
} from './panel'
import { movedPath, pathKey } from './path'
import { rekeyFolder, retargetFolders } from './tree'

export type PaneId = string

export const MAIN: PaneId = 'main'

export interface Pane {
  id: PaneId
  location: PanelLocation | null
  scrollTop: number
  moves: number
}

export const panes = reactive({
  main: { id: MAIN, location: null, scrollTop: 0, moves: 0 } as Pane,
  extra: [] as Pane[],
})

export const panelState = reactive({
  owner: null as string | null,
  revealed: null as { machine: MachineId; path: string; scrollIn?: PaneId | null } | null,
})

export function allPanes(): Pane[] {
  return [panes.main, ...panes.extra]
}

export function paneMachines(): MachineId[] {
  return [...new Set(allPanes().flatMap((p) => (p.location ? [p.location.machine] : [])))]
}

export function paneOf(id: PaneId): Pane | undefined {
  return allPanes().find((p) => p.id === id)
}

const paneKey: InjectionKey<Pane> = Symbol('pane')

export function providePane(pane: Pane): void {
  provide(paneKey, pane)
}

export function usePane(): Pane {
  const pane = inject(paneKey, null)
  if (pane === null) throw new Error('usePane: not inside a file list')
  return pane
}

export function onPaneLeft(left: (id: PaneId) => void): void {
  watch(
    () => {
      const ready = panelReady()
      return new Map(
        allPanes().map(({ id, location: loc }) => [
          id,
          loc && ready ? pathKey(loc.machine, loc.root) : null,
        ]),
      )
    },
    (now, before) => {
      for (const [id, place] of before) if (now.get(id) !== place) left(id)
    },
  )
}

export function moveTo(pane: Pane, loc: PanelLocation | null): void {
  const rootOf = (at: PanelLocation | null) => at && pathKey(at.machine, at.root)
  const sameRoot = rootOf(pane.location) === rootOf(loc)
  pane.moves++
  pane.location = loc && copyLocation(loc)
  if (sameRoot) {
    forgetLoadedOutside(pane)
    return
  }
  pane.scrollTop = 0
  forgetLoaded(pane)
}

function change(pane: Pane, loc: PanelLocation): void {
  if (pane.id === MAIN) changeMain(loc)
  else moveTo(pane, loc)
}

export function setMachine(pane: Pane, m: MachineId): void {
  change(pane, { machine: m, root: '~', expanded: [] })
}

export function setRoot(pane: Pane, path: string, keepUnder = true): void {
  const loc = pane.location
  if (!loc) return
  const expanded = keepUnder ? loc.expanded.filter((e) => isUnder(loc.machine, e, path)) : []
  change(pane, { machine: loc.machine, root: path, expanded })
}

export function goUp(pane: Pane, parent: string): void {
  const loc = pane.location
  if (!loc) return
  const m = loc.machine
  const expanded = loc.expanded.filter((e) => isUnder(m, e, parent))
  if (!expanded.some((e) => pathKey(m, e) === pathKey(m, loc.root))) expanded.push(loc.root)
  change(pane, { machine: m, root: parent, expanded })
}

export function toggleExpanded(pane: Pane, path: string): void {
  const loc = pane.location
  if (!loc) return
  const m = loc.machine
  const key = pathKey(m, path)
  const open = loc.expanded.some((e) => pathKey(m, e) === key)
  const expanded = open
    ? loc.expanded.filter((e) => pathKey(m, e) !== key && !isUnder(m, e, path))
    : [...loc.expanded, path]
  change(pane, { ...loc, expanded })
}

export function settleRoot(pane: Pane, normalized: string): void {
  const loc = pane.location
  if (!loc || loc.root === normalized) return
  rekeyFolder(loc.machine, loc.root, normalized)
  loc.root = normalized
  if (pane.id === MAIN) keepMain()
}

export function reveal(m: MachineId, path: string, scrollIn?: PaneId): void {
  if (scrollIn !== undefined) {
    panelState.revealed = { machine: m, path, scrollIn }
    return
  }
  const shown = panelState.revealed
  if (shown?.machine === m && pathKey(m, shown.path) === pathKey(m, path)) return
  panelState.revealed = { machine: m, path }
}

export function retargetRoots(m: MachineId, from: string, to: string): void {
  const moved = (path: string) => movedPath(m, path, from, to) ?? path
  const retarget = (loc: PanelLocation): PanelLocation =>
    loc.machine !== m
      ? loc
      : { machine: m, root: moved(loc.root), expanded: loc.expanded.map(moved) }
  retargetFolders(m, from, to)
  for (const pane of allPanes()) if (pane.location) pane.location = retarget(pane.location)
  const shown = panelState.revealed
  if (shown?.machine === m) {
    const path = moved(shown.path)
    if (path !== shown.path) panelState.revealed = { ...shown, path }
  }
  retargetRecords(retarget)
}
