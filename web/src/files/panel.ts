// Where the files panel is (PRD-37 C5): the machine, the root folder at its top and the folders
// open below it. Each conversation keeps its own place: the panel follows the current tab's
// conversation (its owner); a file's tab leaves it where it is and marks that file in it.
//
// The places are kept per browser window (sessionStorage, so loading the page again restores
// them), and every change is also written to localStorage, where a new window starts from. At
// most `PANEL_MAX` conversations are kept, the one used longest ago dropped first: the map's key
// order is that order. Signing out forgets both. The panel is not drawn while closed, so all of
// this lives here and not in its component.
import { effectScope, reactive, watch, type EffectScope } from 'vue'
import type { MachineId } from '../api'
import { lockState } from '../lock'
import { machineOf, machinesState } from '../machines'
import { session } from '../session'
import { sessionsOf } from '../sessions'
import { openRightPanel, rightPanelShown } from '../workspace/layout'
import { activeTab, tabs, type Tab } from '../workspace/tabs'
import { filesSupport } from './api'
import { movedPath, osOf, pathKey } from './path'
import { dropFoldersOutside, loadFolder, rekeyFolder, resetTree, treeState } from './tree'

export type PanelLocation = { machine: MachineId; root: string; expanded: string[] }

/** This window's place for each conversation (sessionStorage). */
export const PANEL_KEY = 'alweice-hub-panel'
/** The places of the window changed last, where a new window starts (localStorage). */
export const PANEL_LAST_KEY = 'alweice-hub-panel-last'
/** The most conversations whose place is kept. */
export const PANEL_MAX = 200

export const panelState = reactive({
  /** The conversation whose place this is (`machine/id`); `null` for none. */
  owner: null as string | null,
  /** `null` while the owner's list is still loading: the place is not known yet. */
  location: null as PanelLocation | null,
  /** The file to mark in the tree, wherever it shows. */
  revealed: null as { machine: MachineId; path: string } | null,
})

let records: Record<string, PanelLocation> = {}
let scope: EffectScope | null = null
/**
 * The conversation whose first place waits for its machine's list; `provisional` when the place
 * shown meanwhile is its offline machine's home folder.
 */
let pending: { m: MachineId; id: string; provisional: boolean } | null = null
/** Whether a tab was current since the page loaded. */
let tabSeen = false

const ownerOf = (m: MachineId, id: string) => `${m}/${id}`
const home = (m: MachineId = 'local'): PanelLocation => ({ machine: m, root: '~', expanded: [] })
const copy = (loc: PanelLocation): PanelLocation => ({ ...loc, expanded: [...loc.expanded] })

const isText = (x: unknown): x is string => typeof x === 'string'

function asLocation(x: unknown): PanelLocation | null {
  if (typeof x !== 'object' || x === null) return null
  const l = x as Record<string, unknown>
  if (!isText(l.machine) || !isText(l.root)) return null
  if (!Array.isArray(l.expanded) || !l.expanded.every(isText)) return null
  return { machine: l.machine, root: l.root, expanded: [...(l.expanded as string[])] }
}

function readRecords(): Record<string, PanelLocation> {
  let raw: string | null = null
  try {
    raw = sessionStorage.getItem(PANEL_KEY) ?? localStorage.getItem(PANEL_LAST_KEY)
  } catch {
    return {}
  }
  if (raw === null) return {}
  let saved: unknown
  try {
    saved = JSON.parse(raw)
  } catch {
    return {}
  }
  if (typeof saved !== 'object' || saved === null || Array.isArray(saved)) return {}
  const out: Record<string, PanelLocation> = {}
  for (const [key, value] of Object.entries(saved as Record<string, unknown>)) {
    const loc = asLocation(value)
    if (loc) out[key] = loc
  }
  return out
}

function writeRecords(): void {
  const saved = JSON.stringify(records)
  try {
    sessionStorage.setItem(PANEL_KEY, saved)
    localStorage.setItem(PANEL_LAST_KEY, saved)
  } catch {
    // Storage unavailable (private mode, quota): only the place after loading the page again is
    // lost, which must not break the panel.
  }
}

function forgetRecords(): void {
  records = {}
  try {
    sessionStorage.removeItem(PANEL_KEY)
    localStorage.removeItem(PANEL_LAST_KEY)
  } catch {
    // Nothing kept that could be forgotten.
  }
}

/** Keeps `loc` as `owner`'s place, as the one used last. */
function record(owner: string, loc: PanelLocation): void {
  delete records[owner]
  records[owner] = copy(loc)
  const keys = Object.keys(records)
  for (const key of keys.slice(0, Math.max(0, keys.length - PANEL_MAX))) delete records[key]
  writeRecords()
}

/** Another machine that is known not to be there any more. */
const machineGone = (m: MachineId) =>
  m !== 'local' && machinesState.loaded && !machinesState.order.includes(m)

let moves = 0

/**
 * How many times the panel moved (the user, another conversation, signing out): an answer asked
 * for before a move is out of date. The root read as the machine spells it is not a move.
 */
export function moveCount(): number {
  return moves
}

/** The panel is at `loc` now (`null`: not known yet), kept nowhere. */
function setLocation(loc: PanelLocation | null): void {
  moves++
  panelState.location = loc && copy(loc)
}

/** Puts the panel at `loc`, kept for the owner when there is one. */
function place(loc: PanelLocation): void {
  setLocation(loc)
  if (panelState.owner !== null) record(panelState.owner, loc)
}

/** A change the user made: it replaces a first place still waiting for its list. */
function change(loc: PanelLocation): void {
  pending = null
  place(loc)
}

/** Whether `path` is inside folder `folder` (not the folder itself) on machine `m`. */
export function isUnder(m: MachineId, path: string, folder: string): boolean {
  return keyUnder(pathKey(m, path), pathKey(m, folder), separatorsOf(m))
}

const separatorsOf = (m: MachineId) => {
  const os = osOf(m)
  return os === 'windows' ? ['\\'] : os === 'linux' ? ['/'] : ['/', '\\']
}

function keyUnder(key: string, base: string, seps: string[]): boolean {
  if (seps.some((s) => base.endsWith(s))) return key.startsWith(base) && key !== base
  return seps.some((s) => key.startsWith(base + s))
}

/**
 * `paths` of machine `m` without those inside another of them: an item inside a folder also
 * chosen goes with that folder, and sent on its own as well it would land twice.
 */
export function outermost(m: MachineId, paths: string[]): string[] {
  // Every path is compared with every other one: each key is worked out once.
  const keys = paths.map((p) => pathKey(m, p))
  const seps = separatorsOf(m)
  return paths.filter((_, i) => !keys.some((base) => keyUnder(keys[i]!, base, seps)))
}

/**
 * Moves the panel's places on machine `m` from `from` and everything in it to where they are
 * once `from` became `to` (renamed or moved in the Hub): the place shown, every conversation's,
 * and the folders the tree read. Not a move of the panel (`moveCount` stays): nothing the user
 * asked for changed, the same folders are shown under their new paths.
 */
export function retargetRoots(m: MachineId, from: string, to: string): void {
  const moved = (path: string) => movedPath(m, path, from, to) ?? path
  const retarget = (loc: PanelLocation): PanelLocation =>
    loc.machine !== m
      ? loc
      : { machine: m, root: moved(loc.root), expanded: loc.expanded.map(moved) }
  if (treeState.machine === m) {
    for (const state of [...treeState.folders.values()]) {
      if (state.status !== 'ready') continue
      const path = movedPath(m, state.path, from, to)
      if (path !== null) rekeyFolder(state.path, path)
    }
  }
  const loc = panelState.location
  if (loc) panelState.location = retarget(loc)
  const shown = panelState.revealed
  if (shown?.machine === m) panelState.revealed = { machine: m, path: moved(shown.path) }
  let changed = false
  for (const [owner, saved] of Object.entries(records)) {
    const next = retarget(saved)
    if (next === saved) continue
    records[owner] = next
    changed = true
  }
  if (changed) writeRecords()
}

/** Machine `m`, at its home folder. */
export function setMachine(m: MachineId): void {
  change(home(m))
}

/**
 * Makes `path` the root; the open folders inside it stay open when `keepUnder`, none otherwise.
 */
export function setRoot(path: string, keepUnder = true): void {
  const loc = panelState.location
  if (!loc) return
  const expanded = keepUnder ? loc.expanded.filter((e) => isUnder(loc.machine, e, path)) : []
  change({ machine: loc.machine, root: path, expanded })
}

/** Makes `parent` the root, the root before open in it. */
export function goUp(parent: string): void {
  const loc = panelState.location
  if (!loc) return
  const m = loc.machine
  const expanded = loc.expanded.filter((e) => isUnder(m, e, parent))
  if (!expanded.some((e) => pathKey(m, e) === pathKey(m, loc.root))) expanded.push(loc.root)
  change({ machine: m, root: parent, expanded })
}

/** Opens folder `path` in the tree, or closes it with every folder open inside it. */
export function toggleExpanded(path: string): void {
  const loc = panelState.location
  if (!loc) return
  const m = loc.machine
  const key = pathKey(m, path)
  const open = loc.expanded.some((e) => pathKey(m, e) === key)
  const expanded = open
    ? loc.expanded.filter((e) => pathKey(m, e) !== key && !isUnder(m, e, path))
    : [...loc.expanded, path]
  change({ ...loc, expanded })
}

/** The root as the machine spells it, once read (`~` becomes the home folder's path). */
export function settleRoot(normalized: string): void {
  const loc = panelState.location
  if (!loc || loc.root === normalized) return
  rekeyFolder(loc.root, normalized)
  loc.root = normalized
  if (panelState.owner !== null) record(panelState.owner, loc)
}

/** Opens the panel at folder `path` of machine `m` (PRD-37 I11). */
export function showFolder(m: MachineId, path: string): void {
  openRightPanel()
  const loc = panelState.location
  if (!loc || loc.machine !== m) {
    change({ machine: m, root: path, expanded: [] })
    return
  }
  setRoot(path)
}

/**
 * Marks file or folder `path` of machine `m` where the tree shows it; nothing moves when it does
 * not (PRD-37 I11, decision 26).
 */
export function reveal(m: MachineId, path: string): void {
  panelState.revealed = { machine: m, path }
}

/** The first place of conversation `id` of machine `m`, once its list is there. */
function settlePending(): void {
  if (!pending) return
  const { m, id } = pending
  if (machineGone(m)) {
    pending = null
    place(home())
    return
  }
  const list = sessionsOf(m).sessions
  if (list !== null) {
    const found = list.find((s) => s.id === id)
    pending = null
    place(found ? { machine: m, root: found.cwd, expanded: [] } : home())
    return
  }
  // An offline machine's list may never come: the panel waits on that machine, kept nowhere.
  if (m !== 'local' && machinesState.loaded && machineOf(m)?.state !== 'connected') {
    pending.provisional = true
    setLocation(home(m))
    return
  }
  if (!pending.provisional) setLocation(null)
}

/** The panel follows conversation `id` of machine `m`. */
function enterOwner(m: MachineId, id: string): void {
  const owner = ownerOf(m, id)
  panelState.owner = owner
  pending = null
  const saved = records[owner]
  if (saved) {
    place(machineGone(saved.machine) ? home() : saved)
    return
  }
  pending = { m, id, provisional: false }
  settlePending()
}

/** The conversation tab nearest the tab at `at`, the left one of two as near. */
function nearestSession(list: readonly Tab[], at: number): (Tab & { kind: 'session' }) | null {
  for (let d = 1; d < list.length; d++) {
    for (const i of [at - d, at + d]) {
      const t = list[i]
      if (t?.kind === 'session') return t
    }
  }
  return null
}

function followTab(tab: Tab | null): void {
  const first = !tabSeen
  if (tab) tabSeen = true
  if (tab?.kind === 'session') {
    panelState.revealed = null
    enterOwner(tab.machine, tab.id)
    return
  }
  if (tab === null) panelState.revealed = null
  if (panelState.owner === null) {
    const list = tabs.value
    const near = first && tab ? nearestSession(list, list.indexOf(tab)) : null
    if (near) enterOwner(near.machine, near.id)
    else if (panelState.location === null && pending === null) setLocation(home())
  }
  if (tab?.kind === 'file') reveal(tab.machine, tab.path)
}

const signedOut = () => session.phase === 'ready' && !session.signedIn

function signOut(): void {
  forgetRecords()
  panelState.owner = null
  setLocation(null)
  panelState.revealed = null
  pending = null
  tabSeen = false
  resetTree()
}


/**
 * Follows the current tab, the lists, locking and signing out. App calls it in its setup after
 * `startTabs`, so every mounted App starts as a page just loaded.
 */
export function startFilePanel(): void {
  scope?.stop()
  panelState.owner = null
  panelState.location = null
  panelState.revealed = null
  pending = null
  tabSeen = false
  resetTree()
  records = readRecords()
  scope = effectScope()
  scope.run(() => {
    watch(
      signedOut,
      (out) => {
        if (out) signOut()
      },
      { immediate: true },
    )
    // Signed out, the panel has no place; signing in again starts from the current tab.
    watch(
      () => [activeTab.value, signedOut()] as const,
      ([tab, out]) => {
        if (!out) followTab(tab)
      },
      { immediate: true },
    )
    // The first place waiting for a list, or for an offline machine's.
    watch(
      () => {
        if (!pending) return null
        const list = sessionsOf(pending.m).sessions
        return [
          pending.m,
          pending.id,
          list === null ? 'none' : list.some((s) => s.id === pending!.id),
          machinesState.loaded,
          machinesState.order.join('\u0000'),
          machineOf(pending.m)?.state ?? '',
        ].join('\u0001')
      },
      () => settlePending(),
    )
    // A machine removed takes its place with it.
    watch(
      () => {
        const loc = panelState.location
        return loc !== null && machineGone(loc.machine)
      },
      (gone) => {
        if (gone) change(home())
      },
    )
    // Locking forgets the folders read; unlocking reads them again where the panel was.
    watch(
      () => lockState.locked,
      (locked) => {
        if (locked) resetTree()
      },
    )
    // Memory holds only the folders of where the panel is.
    watch(
      () => {
        const loc = panelState.location
        return loc && [loc.machine, loc.root, ...loc.expanded].join('\u0000')
      },
      () => {
        if (panelState.location) dropFoldersOutside(panelState.location)
      },
    )
    // The root is read once the panel shows a place it has not read, on a machine whose files
    // can be read now; another machine coming back reads it then (offline, older Hub: not).
    watch(
      () => {
        const loc = panelState.location
        if (!loc || !rightPanelShown.value || !panelReady()) return null
        if (filesSupport(loc.machine) !== 'ok') return null
        const key = pathKey(loc.machine, loc.root)
        if (treeState.machine === loc.machine && treeState.folders.has(key)) return null
        return key
      },
      (key) => {
        const loc = panelState.location
        if (key !== null && loc) void loadFolder(loc.machine, loc.root)
      },
      { immediate: true },
    )
    // The root once read, whoever read it (also Retry, or the machine back): its spelling on the
    // machine replaces the one asked for (`~` becomes the home folder).
    watch(
      () => {
        const loc = panelState.location
        if (!loc || treeState.machine !== loc.machine) return null
        const state = treeState.folders.get(pathKey(loc.machine, loc.root))
        return state?.status === 'ready' && state.path !== loc.root ? state.path : null
      },
      (path) => {
        if (path !== null) settleRoot(path)
      },
      { immediate: true },
    )
  })
}

/** Whether the workspace can be read now: signed in, not locked, the core answering. */
export const panelReady = () =>
  session.phase === 'ready' && session.signedIn && !lockState.locked
