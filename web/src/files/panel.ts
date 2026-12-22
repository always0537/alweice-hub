// Where the main file list is (PRD-37 C5): each conversation keeps its own place, and the list
// follows the current tab's conversation (its owner); a file's tab leaves it where it is and marks
// that file in it. Pinned (pin.ts), it stays, and where it goes is kept for no conversation. Also
// what every list (panes.ts) needs done as it moves: its root read, and the folders none shows
// forgotten.
//
// The places are kept per browser window (sessionStorage, so loading the page again restores
// them), and every change is also written to localStorage, where a new window starts from. At
// most `PANEL_MAX` conversations are kept, the one used longest ago dropped first: the map's key
// order is that order. Signing out forgets both. The panel is not drawn while closed, so all of
// this lives here and not in its component.
import { effectScope, watch, type EffectScope } from 'vue'
import type { MachineId } from '../api'
import { lockState } from '../lock'
import { machineOf, machinesState } from '../machines'
import { session } from '../session'
import { sessionsOf } from '../sessions'
import { openRightPanel, rightPanelShown } from '../workspace/layout'
import { activeTab, tabs, type Tab } from '../workspace/tabs'
import { filesSupport } from './api'
import { closePanesGone, panesToKeep, restorePanes } from './extraPanes'
import { noteLoaded } from './keptScroll'
import {
  allPanes,
  moveTo,
  type Pane,
  panelState,
  panes,
  reveal,
  setRoot,
  settleRoot,
} from './panes'
import { osOf, pathKey } from './path'
import { pinned, setPinned } from './pin'
import { asLocation, forgetPanes, readPanes, writePanes } from './savedPanes'
import { dropFoldersOutside, folderOf, loadFolder, resetTree } from './tree'

export type PanelLocation = { machine: MachineId; root: string; expanded: string[] }

/** This window's place for each conversation (sessionStorage). */
export const PANEL_KEY = 'alweice-hub-panel'
/** The places of the window changed last, where a new window starts (localStorage). */
export const PANEL_LAST_KEY = 'alweice-hub-panel-last'
/** The most conversations whose place is kept. */
export const PANEL_MAX = 200

let records: Record<string, PanelLocation> = {}
let scope: EffectScope | null = null
/**
 * The conversation whose first place waits for its machine's list; `provisional` when the place
 * shown meanwhile is its offline machine's home folder.
 */
let pending: { m: MachineId; id: string; provisional: boolean } | null = null
/** Whether a tab was current since the page loaded, or since the pinned list's machine went. */
let tabSeen = false
/** The tab followed last: once it closes, `activeTab` no longer says what it was. */
let lastTab: Tab | null = null

const ownerOf = (m: MachineId, id: string) => `${m}/${id}`
const home = (m: MachineId = 'local'): PanelLocation => ({ machine: m, root: '~', expanded: [] })
export const copyLocation = (loc: PanelLocation): PanelLocation => ({ ...loc, expanded: [...loc.expanded] })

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
  records[owner] = copyLocation(loc)
  const keys = Object.keys(records)
  for (const key of keys.slice(0, Math.max(0, keys.length - PANEL_MAX))) delete records[key]
  writeRecords()
}

/** Another machine that is known not to be there any more. */
export const machineGone = (m: MachineId) =>
  m !== 'local' && machinesState.loaded && !machinesState.order.includes(m)

export function keepMain(): void {
  const loc = panes.main.location
  if (loc && panelState.owner !== null && !pinned.value) record(panelState.owner, loc)
}

/** Puts the main list at `loc`, kept for the owner when there is one and the list is not pinned. */
function place(loc: PanelLocation): void {
  moveTo(panes.main, loc)
  keepMain()
}

/** The user moved the main list: a first place still waiting for its conversation is dropped. */
export function changeMain(loc: PanelLocation): void {
  pending = null
  place(loc)
}

export function retargetRecords(retarget: (loc: PanelLocation) => PanelLocation): void {
  let changed = false
  for (const [owner, saved] of Object.entries(records)) {
    const next = retarget(saved)
    if (next === saved) continue
    records[owner] = next
    changed = true
  }
  if (changed) writeRecords()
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

/** Opens the panel, the main list at folder `path` of machine `m` (PRD-37 I11). */
export function showFolder(m: MachineId, path: string): void {
  openRightPanel()
  const loc = panes.main.location
  if (!loc || loc.machine !== m) {
    changeMain({ machine: m, root: path, expanded: [] })
    return
  }
  setRoot(panes.main, path)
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
    moveTo(panes.main, home(m))
    return
  }
  if (!pending.provisional) moveTo(panes.main, null)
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

type SessionTab = Tab & { kind: 'session' }

/**
 * The conversation tab nearest the tab at `at` (itself when it is one; `at` -1 for no current
 * tab: from the left), the left one of two as near.
 */
function nearestSession(list: readonly Tab[], at: number): SessionTab | null {
  for (let d = 0; d <= list.length; d++) {
    for (const i of [at - d, at + d]) {
      const t = list[i]
      if (t?.kind === 'session') return t
    }
  }
  return null
}

/** The conversation the main list is to follow: the owner while its tab is open, else the nearest. */
function currentSession(): SessionTab | null {
  // The tabs of a machine removed are about to close.
  const list = tabs.value.filter((t) => !machineGone(t.machine))
  const own = list.find((t) => t.kind === 'session' && ownerOf(t.machine, t.id) === panelState.owner)
  if (own) return own as SessionTab
  const tab = activeTab.value
  return nearestSession(list, tab ? list.indexOf(tab) : -1)
}

/** At this computer's home folder, following no conversation: kept for none. */
function goHome(): void {
  panelState.owner = null
  pending = null
  moveTo(panes.main, home())
}

/** Puts the main list where the current conversation has it. */
export function followCurrent(): void {
  const tab = currentSession()
  if (tab) enterOwner(tab.machine, tab.id)
  else goHome()
}

/** A first place still waiting for its conversation no longer moves the main list. */
export function dropFirstPlace(): void {
  pending = null
}

/** The pinned list's machine was removed. */
function leaveGoneMachine(): void {
  setPinned(false)
  if (lastTab === null || !machineGone(lastTab.machine)) {
    followCurrent()
    return
  }
  // The current tab closes with its machine: the tab gone to next is followed, a file's to the
  // conversation nearest it, as when the page loads.
  goHome()
  tabSeen = false
}

function followTab(tab: Tab | null): void {
  const first = !tabSeen
  lastTab = tab
  if (tab) tabSeen = true
  if (tab?.kind === 'session') {
    panelState.revealed = null
    if (pinned.value) panelState.owner = ownerOf(tab.machine, tab.id)
    else enterOwner(tab.machine, tab.id)
    return
  }
  if (tab === null) panelState.revealed = null
  if (panelState.owner === null) {
    const list = tabs.value
    const near = first && tab ? nearestSession(list, list.indexOf(tab)) : null
    if (near && pinned.value) panelState.owner = ownerOf(near.machine, near.id)
    else if (near) enterOwner(near.machine, near.id)
    else if (panes.main.location === null && pending === null) moveTo(panes.main, home())
  }
  if (tab?.kind === 'file') reveal(tab.machine, tab.path)
}

const signedOut = () => session.phase === 'ready' && !session.signedIn

function signOut(): void {
  forgetRecords()
  setPinned(false)
  restorePanes([])
  // After: unpinning and closing the lists are written as they happen.
  forgetPanes()
  panelState.owner = null
  moveTo(panes.main, null)
  panelState.revealed = null
  pending = null
  tabSeen = false
  lastTab = null
  resetTree()
}

/**
 * The roots shown but not read yet, on machines whose files can be read now: not offline, nor
 * with an older Hub. A machine that comes back is among them then.
 */
function unreadRoots(): PanelLocation[] {
  if (!rightPanelShown.value || !panelReady()) return []
  return allPanes()
    .map((p) => p.location)
    .filter((loc) => loc !== null)
    .filter(
      (loc) =>
        filesSupport(loc.machine) === 'ok' && folderOf(loc.machine, loc.root) === undefined,
    )
}

/** The lists whose root the machine spells another way, with that spelling. */
function rootsToSettle(): { pane: Pane; path: string }[] {
  return allPanes().flatMap((pane) => {
    const loc = pane.location
    const state = loc ? folderOf(loc.machine, loc.root) : undefined
    if (state?.status !== 'ready' || state.path === loc?.root) return []
    return [{ pane, path: state.path }]
  })
}

/**
 * Follows the current tab, the lists, locking and signing out. App calls it in its setup after
 * `startTabs`, so every mounted App starts as a page just loaded.
 */
export function startFilePanel(): void {
  scope?.stop()
  // Before the tab is followed, which would move a list not pinned.
  const saved = readPanes()
  setPinned(saved.pinned !== null)
  panes.main.location = saved.pinned
  panes.main.scrollTop = 0
  panelState.owner = null
  restorePanes(saved.extra)
  panelState.revealed = null
  pending = null
  tabSeen = false
  lastTab = null
  resetTree()
  records = readRecords()
  scope = effectScope()
  scope.run(() => {
    const kept = () => ({ pinned: pinned.value ? panes.main.location : null, extra: panesToKeep() })
    watch(
      () => JSON.stringify(kept()),
      () => writePanes(kept()),
      { flush: 'sync' },
    )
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
    // A machine removed takes the main list's place with it.
    watch(
      () => {
        const loc = panes.main.location
        return loc !== null && machineGone(loc.machine)
      },
      (gone) => {
        if (!gone) return
        if (pinned.value) leaveGoneMachine()
        else changeMain(home())
      },
      { immediate: true },
    )
    closePanesGone()
    // Locking forgets the folders read; unlocking reads them again where the panel was.
    watch(
      () => lockState.locked,
      (locked) => {
        if (!locked) return
        noteLoaded()
        resetTree()
      },
    )
    // Memory holds only the folders of where the lists are. While the main one's place is not
    // known, what was read stays: it may be shown again.
    watch(
      () =>
        allPanes()
          .map((p) => p.location && [p.location.machine, p.location.root, ...p.location.expanded])
          .map((parts) => parts?.join('\u0000') ?? '')
          .join('\u0001'),
      () => {
        if (panes.main.location === null) return
        dropFoldersOutside(allPanes().flatMap((p) => (p.location ? [p.location] : [])))
      },
    )
    // A root is read once a list shows a place not read.
    watch(
      () =>
        unreadRoots()
          .map((loc) => pathKey(loc.machine, loc.root))
          .join('\u0001'),
      () => {
        for (const { machine, root } of unreadRoots()) {
          // Two lists at the same root: read once.
          if (folderOf(machine, root) === undefined) void loadFolder(machine, root)
        }
      },
      { immediate: true },
    )
    // A root once read, whoever read it (also Retry, or the machine back): its spelling on the
    // machine replaces the one asked for (`~` becomes the home folder).
    watch(
      () =>
        rootsToSettle()
          .map(({ pane, path }) => `${pane.id}\u0000${path}`)
          .join('\u0001'),
      () => {
        // Worked out before any is settled: settling one list's root moves the folder read, which
        // another list at the same root then no longer finds under the old spelling.
        for (const { pane, path } of rootsToSettle()) settleRoot(pane, path)
      },
      { immediate: true },
    )
  })
}

/** Whether the workspace can be read now: signed in, not locked, the core answering. */
export const panelReady = () =>
  session.phase === 'ready' && session.signedIn && !lockState.locked
