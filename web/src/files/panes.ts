// The file lists of the right column (PRD-43 I3), "panes" here, and where each one is: its machine,
// the root folder at its top and the folders open below it. The main list follows the
// conversations (panel.ts keeps its place for each); any other stays where the user put it. What
// is not of one list, the conversation followed and the file marked, is in `panelState`.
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

/** `main`, or `p1`, `p2`… for the lists added; it means nothing outside this window. */
export type PaneId = string

export const MAIN: PaneId = 'main'

export interface Pane {
  id: PaneId
  /** `null` while not known yet (the main list's, waiting for its conversation's). */
  location: PanelLocation | null
  /**
   * How far its tree is scrolled, or is to be once what it showed is read again; only in memory.
   */
  scrollTop: number
  /**
   * How many times the list moved (the user, another conversation, signing out): an answer asked
   * for before a move is out of date. The root read as the machine spells it, or renamed in the
   * Hub, is not a move. Read it in callbacks only: a computed or a watch's source that reads it
   * runs again on every move.
   */
  moves: number
}

export const panes = reactive({
  main: { id: MAIN, location: null, scrollTop: 0, moves: 0 } as Pane,
  extra: [] as Pane[],
})

export const panelState = reactive({
  /** The conversation the main list follows (`machine/id`); `null` for none. */
  owner: null as string | null,
  /**
   * The file to mark in every tree that shows it. `scrollIn`: the list that scrolls to it; when
   * not given the main one, unless pinned; `null` for none (an added list has scrolled to it).
   */
  revealed: null as { machine: MachineId; path: string; scrollIn?: PaneId | null } | null,
})

export function allPanes(): Pane[] {
  return [panes.main, ...panes.extra]
}

/** The machines the lists are on, each once, in the order of the lists. */
export function paneMachines(): MachineId[] {
  return [...new Set(allPanes().flatMap((p) => (p.location ? [p.location.machine] : [])))]
}

export function paneOf(id: PaneId): Pane | undefined {
  return allPanes().find((p) => p.id === id)
}

const paneKey: InjectionKey<Pane> = Symbol('pane')

/** Makes `pane` the list of the components below the one calling this in its setup. */
export function providePane(pane: Pane): void {
  provide(paneKey, pane)
}

export function usePane(): Pane {
  const pane = inject(paneKey, null)
  if (pane === null) throw new Error('usePane: not inside a file list')
  return pane
}

/**
 * Calls `left` with each list that is not where it was any more: on another machine or root, taken
 * away, or the workspace closed (signed out, locked).
 */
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

/** `pane` is at `loc` now (`null`: not known yet), kept nowhere. Another root starts at its top. */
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

/** A change the user made; the main list's is kept for its conversation, unless pinned. */
function change(pane: Pane, loc: PanelLocation): void {
  if (pane.id === MAIN) changeMain(loc)
  else moveTo(pane, loc)
}

/** Machine `m`, at its home folder. */
export function setMachine(pane: Pane, m: MachineId): void {
  change(pane, { machine: m, root: '~', expanded: [] })
}

/**
 * Makes `path` the root; the open folders inside it stay open when `keepUnder`, none otherwise.
 */
export function setRoot(pane: Pane, path: string, keepUnder = true): void {
  const loc = pane.location
  if (!loc) return
  const expanded = keepUnder ? loc.expanded.filter((e) => isUnder(loc.machine, e, path)) : []
  change(pane, { machine: loc.machine, root: path, expanded })
}

/** Makes `parent` the root, the root before open in it. */
export function goUp(pane: Pane, parent: string): void {
  const loc = pane.location
  if (!loc) return
  const m = loc.machine
  const expanded = loc.expanded.filter((e) => isUnder(m, e, parent))
  if (!expanded.some((e) => pathKey(m, e) === pathKey(m, loc.root))) expanded.push(loc.root)
  change(pane, { machine: m, root: parent, expanded })
}

/** Opens folder `path` in the tree, or closes it with every folder open inside it. */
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

/** The root as the machine spells it, once read (`~` becomes the home folder's path). */
export function settleRoot(pane: Pane, normalized: string): void {
  const loc = pane.location
  if (!loc || loc.root === normalized) return
  rekeyFolder(loc.machine, loc.root, normalized)
  loc.root = normalized
  if (pane.id === MAIN) keepMain()
}

/**
 * Marks file or folder `path` of machine `m` where a tree shows it; nothing moves when none does
 * (PRD-37 I11, decision 26). With `scrollIn` that list scrolls to it, and each call asks anew;
 * without, the file already marked stays as it was asked for: a path typed in a list opens the
 * file's tab, which marks it once more.
 */
export function reveal(m: MachineId, path: string, scrollIn?: PaneId): void {
  if (scrollIn !== undefined) {
    panelState.revealed = { machine: m, path, scrollIn }
    return
  }
  const shown = panelState.revealed
  if (shown?.machine === m && pathKey(m, shown.path) === pathKey(m, path)) return
  panelState.revealed = { machine: m, path }
}

/**
 * Moves the places on machine `m` from `from` and everything in it to where they are once `from`
 * became `to` (renamed or moved in the Hub): every list's, every conversation's, the file marked,
 * and the folders read. Not a move of a list (`moves` stays): nothing the user asked for changed,
 * the same folders are shown under their new paths.
 */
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
    // The same object is the same request to show it: one untouched does not scroll again.
    if (path !== shown.path) panelState.revealed = { ...shown, path }
  }
  retargetRecords(retarget)
}
