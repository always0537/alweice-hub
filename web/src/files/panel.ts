import { effectScope, shallowRef, watch, type EffectScope } from 'vue'
import type { MachineId } from '../api'
import { lockState } from '../lock'
import { machineOf, machinesState } from '../machines'
import { session } from '../session'
import { sessionsOf } from '../sessions'
import { rightPanelShown } from '../workspace/layout'
import { activeTab, tabs, type Tab } from '../workspace/tabs'
import { filesSupport } from './api'
import { activeToKeep, closePanesGone, panesToKeep, restorePanes } from './extraPanes'
import { noteLoaded } from './keptScroll'
import {
  allPanes,
  moveTo,
  type Pane,
  panelState,
  panes,
  reveal,
  settleRoot,
} from './panes'
import { osOf, pathKey } from './path'
import { pinned, setPinned } from './pin'
import { asLocation, forgetPanes, readPanes, writePanes } from './savedPanes'
import { dropFoldersOutside, folderOf, loadFolder, resetTree } from './tree'

export type PanelLocation = { machine: MachineId; root: string; expanded: string[] }

export const PANEL_KEY = 'alweice-hub-panel'
export const PANEL_LAST_KEY = 'alweice-hub-panel-last'
export const PANEL_MAX = 200

let records: Record<string, PanelLocation> = {}
let scope: EffectScope | null = null
const pending = shallowRef<{ m: MachineId; id: string; provisional: boolean } | null>(null)
let tabSeen = false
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
    // Storage throws when it is full, or not allowed (private mode).
  }
}

function forgetRecords(): void {
  records = {}
  try {
    sessionStorage.removeItem(PANEL_KEY)
    localStorage.removeItem(PANEL_LAST_KEY)
  } catch {
  }
}

function record(owner: string, loc: PanelLocation): void {
  delete records[owner]
  records[owner] = copyLocation(loc)
  const keys = Object.keys(records)
  for (const key of keys.slice(0, Math.max(0, keys.length - PANEL_MAX))) delete records[key]
  writeRecords()
}

export const machineGone = (m: MachineId) =>
  m !== 'local' && machinesState.loaded && !machinesState.order.includes(m)

export function keepMain(): void {
  const loc = panes.main.location
  if (loc && panelState.owner !== null && !pinned.value) record(panelState.owner, loc)
}

function place(loc: PanelLocation): void {
  moveTo(panes.main, loc)
  keepMain()
}

export function changeMain(loc: PanelLocation): void {
  pending.value = null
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

export function outermost(m: MachineId, paths: string[]): string[] {
  const keys = paths.map((p) => pathKey(m, p))
  const seps = separatorsOf(m)
  return paths.filter((_, i) => !keys.some((base) => keyUnder(keys[i]!, base, seps)))
}

function settlePending(): void {
  if (!pending.value) return
  const { m, id } = pending.value
  if (machineGone(m)) {
    pending.value = null
    place(home())
    return
  }
  const list = sessionsOf(m).sessions
  if (list !== null) {
    const found = list.find((s) => s.id === id)
    pending.value = null
    place(found ? { machine: m, root: found.cwd, expanded: [] } : home())
    return
  }
  if (m !== 'local' && machinesState.loaded && machineOf(m)?.state !== 'connected') {
    pending.value.provisional = true
    moveTo(panes.main, home(m))
    return
  }
  if (!pending.value.provisional) moveTo(panes.main, null)
}

function enterOwner(m: MachineId, id: string): void {
  const owner = ownerOf(m, id)
  panelState.owner = owner
  pending.value = null
  const saved = records[owner]
  if (saved) {
    place(machineGone(saved.machine) ? home() : saved)
    return
  }
  pending.value = { m, id, provisional: false }
  settlePending()
}

type SessionTab = Tab & { kind: 'session' }

function nearestSession(list: readonly Tab[], at: number): SessionTab | null {
  for (let d = 0; d <= list.length; d++) {
    for (const i of [at - d, at + d]) {
      const t = list[i]
      if (t?.kind === 'session') return t
    }
  }
  return null
}

function currentSession(): SessionTab | null {
  const list = tabs.value.filter((t) => !machineGone(t.machine))
  const own = list.find((t) => t.kind === 'session' && ownerOf(t.machine, t.id) === panelState.owner)
  if (own) return own as SessionTab
  const tab = activeTab.value
  return nearestSession(list, tab ? list.indexOf(tab) : -1)
}

function goHome(): void {
  panelState.owner = null
  pending.value = null
  moveTo(panes.main, home())
}

export function followCurrent(): void {
  const tab = currentSession()
  if (tab) enterOwner(tab.machine, tab.id)
  else goHome()
}

export function dropFirstPlace(): void {
  pending.value = null
}

function leaveGoneMachine(): void {
  setPinned(false)
  if (lastTab === null || !machineGone(lastTab.machine)) {
    followCurrent()
    return
  }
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
  if (tab?.kind !== 'file') panelState.revealed = null
  if (panelState.owner === null) {
    const list = tabs.value
    const near = first && tab ? nearestSession(list, list.indexOf(tab)) : null
    if (near && pinned.value) panelState.owner = ownerOf(near.machine, near.id)
    else if (near) enterOwner(near.machine, near.id)
    else if (panes.main.location === null && pending.value === null) moveTo(panes.main, home())
  }
  if (tab?.kind === 'file') reveal(tab.machine, tab.path)
}

const signedOut = () => session.phase === 'ready' && !session.signedIn

function signOut(): void {
  forgetRecords()
  setPinned(false)
  restorePanes([])
  forgetPanes()
  panelState.owner = null
  moveTo(panes.main, null)
  panelState.revealed = null
  pending.value = null
  tabSeen = false
  lastTab = null
  resetTree()
}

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

function rootsToSettle(): { pane: Pane; path: string }[] {
  return allPanes().flatMap((pane) => {
    const loc = pane.location
    const state = loc ? folderOf(loc.machine, loc.root) : undefined
    if (state?.status !== 'ready' || state.path === loc?.root) return []
    return [{ pane, path: state.path }]
  })
}

export function startFilePanel(): void {
  scope?.stop()
  const saved = readPanes()
  setPinned(saved.pinned !== null)
  panes.main.location = saved.pinned
  panes.main.scrollTop = 0
  panelState.owner = null
  restorePanes(saved.extra, saved.active)
  panelState.revealed = null
  pending.value = null
  tabSeen = false
  lastTab = null
  resetTree()
  records = readRecords()
  scope = effectScope()
  scope.run(() => {
    const kept = () => ({
      pinned: pinned.value ? panes.main.location : null,
      extra: panesToKeep(),
      active: activeToKeep(),
    })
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
    watch(
      () => [activeTab.value, signedOut()] as const,
      ([tab, out]) => {
        if (!out) followTab(tab)
      },
      { immediate: true },
    )
    watch(
      () => {
        if (!pending.value) return null
        const list = sessionsOf(pending.value.m).sessions
        return [
          pending.value.m,
          pending.value.id,
          list === null ? 'none' : list.some((s) => s.id === pending.value!.id),
          machinesState.loaded,
          machinesState.order.join('\u0000'),
          machineOf(pending.value.m)?.state ?? '',
        ].join('\u0001')
      },
      () => settlePending(),
    )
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
    watch(
      () => lockState.locked,
      (locked) => {
        if (!locked) return
        noteLoaded()
        resetTree()
      },
    )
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
    watch(
      () =>
        unreadRoots()
          .map((loc) => pathKey(loc.machine, loc.root))
          .join('\u0001'),
      () => {
        for (const { machine, root } of unreadRoots()) {
          if (folderOf(machine, root) === undefined) void loadFolder(machine, root)
        }
      },
      { immediate: true },
    )
    watch(
      () =>
        rootsToSettle()
          .map(({ pane, path }) => `${pane.id}\u0000${path}`)
          .join('\u0001'),
      () => {
        for (const { pane, path } of rootsToSettle()) settleRoot(pane, path)
      },
      { immediate: true },
    )
  })
}

export const panelReady = () =>
  session.phase === 'ready' && session.signedIn && !lockState.locked
