// A file's address holds a code, never the path itself, so the history has no file names.
import {
  computed,
  type ComputedRef,
  nextTick,
  onScopeDispose,
  reactive,
  ref,
  type Ref,
  shallowRef,
  watch,
  type WatchStopHandle,
} from 'vue'
import type { RouteLocationNormalizedLoaded, Router } from 'vue-router'
import { Unreachable, type MachineId } from '../api'
import { setKeptConversations } from '../conversations'
import { encodeFileLink, type FileLink, resolveFileLink } from '../files/api'
import { retargetDrafts } from '../files/edit/drafts'
import { editOf, retargetEdits, saveBeforeRetarget } from '../files/edit/edits'
import { hub } from '../files/edit/reach'
import { hasText } from '../files/edit/tabEdits'
import { retargetFileTabs } from '../files/fileTabs'
import { baseName, joinPath, movedPath, parentOf, pathKey } from '../files/path'
import { showGoneAt } from '../gone'
import { lockState } from '../lock'
import { machineOf, machinesState } from '../machines'
import { sessionPath, terminalPath } from '../paths'
import { selectedMachine, selectedSessionId, selectedTerminalId } from '../selected'
import { session } from '../session'
import { sessionsOf, titleOf } from '../sessions'
import { terminalOf, terminalsOf } from '../terminals'
import { texts } from '../texts'
import { setRightDrawer, ui } from '../ui'
import { focusContent, narrowScreen } from './layout'
import {
  asTab,
  changeParts,
  type Layout,
  oneEmptyPart,
  type PartBox,
  type PartId,
  partsIn,
  partWith,
  readLayout,
  type Rect,
  rectsOf,
  type Side,
  type Size,
  tabKey,
  withCurrent,
  withDividerMoved,
  withoutTab,
  withPart,
  withTab,
} from './parts'

export { tabKey }
export type { Layout, PartId, Side }

export type DiffGroup = 'uncommitted' | 'committed'

export type Tab =
  | { kind: 'session'; machine: MachineId; id: string }
  | { kind: 'terminal'; machine: MachineId; id: string }
  | { kind: 'file'; machine: MachineId; path: string; line?: number; mode?: 'edit' }
  | {
      kind: 'diff'
      machine: MachineId
      root: string
      path: string
      from: string | null
      group: DiffGroup
    }
type FileOf = Tab & { kind: 'file' }
export type ListedTab = Tab & { kind: 'session' | 'terminal' }
type CodedTab = Tab & { kind: 'file' | 'diff' }

export type FileMode = 'view' | 'edit'

export interface PartView {
  id: PartId
  tabs: readonly Tab[]
  active: Tab | null
}

export type Target = { part: PartId; index?: number } | { part: PartId; side: Side }

/** Stored as `{v: 2, layout, window}` (sessionStorage). */
export const TABS_KEY = 'alweice-hub-tabs'
/** Stored as `{tabs, active}` (localStorage). */
export const TABS_LAST_KEY = 'alweice-hub-tabs-last'

const state = shallowRef<Layout>(oneEmptyPart('a1'))
export const layout: Readonly<Ref<Layout>> = state

const views = new WeakMap<PartBox, PartView>()
function viewOf(box: PartBox): PartView {
  let view = views.get(box)
  if (view === undefined) {
    const active = box.tabs.find((t) => tabKey(t) === box.active) ?? null
    view = { id: box.id, tabs: box.tabs, active }
    views.set(box, view)
  }
  return view
}
const numberOf = (id: PartId) => Number(id.slice(1))

export const parts: ComputedRef<PartView[]> = computed(() =>
  partsIn(state.value.root)
    .sort((a, b) => numberOf(a.id) - numberOf(b.id))
    .map(viewOf),
)
export const currentPart: Readonly<Ref<PartId>> = computed(() => state.value.current)

export const tabs: ComputedRef<readonly Tab[]> = computed<readonly Tab[]>((before) => {
  const now = parts.value.flatMap((p) => p.tabs)
  return before?.length === now.length && now.every((t, i) => t === before[i]) ? before : now
})

const away = ref(false)
export const activeTab: ComputedRef<Tab | null> = computed(() =>
  away.value ? null : (parts.value.find((p) => p.id === currentPart.value)?.active ?? null),
)

let router: Router | null = null
let lastRoute: RouteLocationNormalizedLoaded | null = null
let undecided = false
let beside: string | null = null
const writing: { to: string }[] = []
let turn = 0
type Back = { before: Layout; text: Tab; picked: CodedTab[] }
let leaving: Back | undefined
let pick = 0
let question: { tab: Tab } | null = null
let popped: { to: string; step: -1 | 1 } | null = null
let cameBy: -1 | 0 | 1 = 0
let wasAway = false
let stepTimer: ReturnType<typeof setTimeout> | undefined
const STEP_MS = 300
let lastId = 1
const used = new Map<PartId, number>()
let uses = 0

const waiting = ref(false)
export const waitingElsewhere: Readonly<Ref<boolean>> = waiting
const taken = ref(false)
const stepping = ref(false)
export const steppingOver: Readonly<Ref<boolean>> = stepping

export const fileLinkState = reactive({ state: 'none' as 'none' | 'resolving' | 'gone' })
export const onFileAddress = (): boolean => typeof lastRoute?.params.code === 'string'
const codeOfTab = new Map<string, string>()
const fileOfCode = new Map<string, FileLink>()
const askedCodes = new Map<string, Promise<CodeAnswer>>()
let resolving: string | null = null

function linkedDiff(tab: CodedTab): FileLink['diff'] {
  if (tab.kind === 'file') return undefined
  const { root, group, from } = tab
  return { root, group, from }
}

const tabOfLink = ({ machine, path, diff }: FileLink): CodedTab =>
  diff ? { kind: 'diff', machine, path, ...diff } : { kind: 'file', machine, path }

const codeKey = (tab: Tab): string =>
  tab.kind === 'diff' ? `${tabKey(tab)}\u0000${tab.from ?? ''}` : tabKey(tab)

function remember(code: string, tab: CodedTab): void {
  codeOfTab.set(codeKey(tab), code)
  fileOfCode.set(code, { machine: tab.machine, path: tab.path, diff: linkedDiff(tab) })
}

function forgetCodes(): void {
  codeOfTab.clear()
  fileOfCode.clear()
  resolving = null
}

const sessionTab = (m: MachineId, id: string): ListedTab => ({ kind: 'session', machine: m, id })
const terminalTab = (m: MachineId, id: string): ListedTab => ({ kind: 'terminal', machine: m, id })

type Address = Pick<RouteLocationNormalizedLoaded, 'path' | 'params'>

function listedTabAt(route: Address): ListedTab | null {
  const m = selectedMachine(route)
  const session = selectedSessionId(route)
  if (session !== null) return sessionTab(m, session)
  const terminal = selectedTerminalId(route)
  return terminal === null ? null : terminalTab(m, terminal)
}

export const isListed = (tab: Tab): tab is ListedTab =>
  tab.kind === 'session' || tab.kind === 'terminal'

const listOf = ({ kind, machine }: ListedTab): readonly { id: string }[] | null =>
  kind === 'session' ? sessionsOf(machine).sessions : terminalsOf(machine).terminals

export function shownListedTab(route: Address): ListedTab | null {
  const listed = listedTabAt(route)
  if (listed === null) return null
  const tab = activeTab.value
  const other = tab !== null && tabKey(tab) !== tabKey(listed)
  const notHere = other || waiting.value || taken.value || stepping.value
  return notHere && router !== null ? null : listed
}

export function shownSession(route: Address): { machine: MachineId; id: string } | null {
  const shown = shownListedTab(route)
  return shown?.kind === 'session' ? { machine: shown.machine, id: shown.id } : null
}

export const partsInView: ComputedRef<PartView[]> = computed(() =>
  narrowScreen.value ? parts.value.filter((p) => p.id === currentPart.value) : parts.value,
)

export function tabsInView(): Tab[] {
  return partsInView.value.flatMap((p) => {
    const tab = p.id === currentPart.value ? activeTab.value : p.active
    return tab ? [tab] : []
  })
}

export function shownInParts(): (Tab & { kind: 'session' })[] {
  if (router === null) return []
  const unsettled = waiting.value || stepping.value ? activeTab.value : null
  return tabsInView().filter((t) => t.kind === 'session' && t !== unsettled) as (Tab & {
    kind: 'session'
  })[]
}

function machineGone(m: MachineId): boolean {
  return m !== 'local' && machinesState.loaded && !machinesState.order.includes(m)
}

function gone(t: Tab): boolean {
  if (machineGone(t.machine)) return true
  if (!isListed(t)) return false
  const listed = listOf(t)
  return listed !== null && !listed.some((s) => s.id === t.id)
}

type CodeAnswer = 'known' | 'refused' | 'unreachable'

function learnCode(t: CodedTab): Promise<CodeAnswer> {
  const key = codeKey(t)
  const before = askedCodes.get(key)
  if (before) return before
  const asked: Promise<CodeAnswer> = encodeFileLink(t.machine, t.path, linkedDiff(t))
    .then(
      (code): CodeAnswer => {
        remember(code, t)
        return 'known'
      },
      (e: unknown): CodeAnswer => (e instanceof Unreachable ? 'unreachable' : 'refused'),
    )
    .finally(() => {
      if (askedCodes.get(key) === asked) askedCodes.delete(key)
    })
  askedCodes.set(key, asked)
  return asked
}

function currentAddress(): string | null {
  const t = activeTab.value
  if (t === null) return '/'
  if (t.kind === 'session') return sessionPath(t.machine, t.id)
  if (t.kind === 'terminal') return terminalPath(t.machine, t.id)
  const code = codeOfTab.get(codeKey(t))
  if (code === undefined) return null
  const path =
    t.machine === 'local' ? `/files/${code}` : `/m/${encodeURIComponent(t.machine)}/files/${code}`
  return t.kind === 'diff' || t.line === undefined ? path : `${path}?line=${t.line}`
}

function fileTabOf(m: MachineId, path: string): FileOf | null {
  const key = pathKey(m, path)
  const found = tabs.value.find((t) => t.kind === 'file' && pathKey(t.machine, t.path) === key)
  return (found as FileOf | undefined) ?? null
}

export function isSame(a: Tab, b: Tab): boolean {
  if (a.kind === 'file' && b.kind === 'file') {
    return pathKey(a.machine, a.path) === pathKey(b.machine, b.path)
  }
  return tabKey(a) === tabKey(b)
}

const openTabOf = (tab: Tab): Tab | null => tabs.value.find((t) => isSame(t, tab)) ?? null

type Elsewhere = (tab: Tab, line: number | undefined, how: 'click' | 'address') => Promise<boolean>
let elsewhere: Elsewhere | null = null
let skipInHistory: ((tab: Tab) => boolean) | null = null

export function setElsewhere(fn: Elsewhere | null): void {
  elsewhere = fn
}

export function setSkipInHistory(fn: ((tab: Tab) => boolean) | null): void {
  skipInHistory = fn
}

async function isElsewhere(ask: Elsewhere, tab: Tab, how: 'click' | 'address'): Promise<boolean> {
  try {
    return await ask(tab, tab.kind === 'file' ? tab.line : undefined, how)
  } catch {
    return false
  }
}

function put(next: Layout): void {
  for (const p of partsIn(next.root)) lastId = Math.max(lastId, numberOf(p.id))
  used.set(next.current, ++uses)
  state.value = next
}

const nextId = (): PartId => `a${lastId + 1}`
const newId = (): PartId => `a${++lastId}`

const latest = (ids: PartId[]): PartId =>
  ids.reduce((a, b) => ((used.get(b) ?? 0) > (used.get(a) ?? 0) ? b : a))

const partOf = (l: Layout, id: PartId) => partsIn(l.root).find((p) => p.id === id)

export function withTabChanged(l: Layout, key: string, next: Tab): Layout {
  return changeParts(l, (p) => {
    if (!p.tabs.some((t) => tabKey(t) === key)) return p
    return {
      ...p,
      tabs: p.tabs.map((t) => (tabKey(t) === key ? next : t)),
      active: p.active === key ? tabKey(next) : p.active,
    }
  })
}

function besideCurrent(part: PartBox): number {
  if (away.value && part.id === state.value.current) return part.tabs.length
  const at = part.tabs.findIndex((t) => tabKey(t) === part.active)
  return at < 0 ? part.tabs.length : at + 1
}

function besideBefore(part: PartBox): number {
  const at = part.tabs.findIndex((t) => tabKey(t) === beside)
  return at < 0 ? part.tabs.length : at + 1
}

export function fileModeOf(m: MachineId, path: string): FileMode {
  return fileTabOf(m, path)?.mode ?? 'view'
}

export function setFileMode(m: MachineId, path: string, mode: FileMode): void {
  const tab = fileTabOf(m, path)
  if (tab === null || (tab.mode ?? 'view') === mode) return
  const { mode: _, ...rest } = tab
  put(withTabChanged(state.value, tabKey(tab), mode === 'edit' ? { ...rest, mode } : rest))
}

type How = 'push' | 'replace'
type Showing = {
  how?: How
  picked?: boolean
  focus?: boolean
  back?: Back
  after?: Promise<void>
}
type Following = Pick<Showing, 'focus' | 'back' | 'after'> & { notice?: boolean }

const isAt = (route: RouteLocationNormalizedLoaded, target: { path: string; query: object }) =>
  route.path === target.path && route.query.line === (target.query as { line?: string }).line

async function follow(
  how: How,
  { notice = false, focus = false, back, after }: Following = {},
): Promise<void> {
  const mine = ++turn
  leaving = undefined
  if (after) {
    await after
    if (mine !== turn) return
  }
  const r = router
  if (r === null) return
  const tab = activeTab.value
  if (tab !== null && !isListed(tab) && currentAddress() === null) {
    leaving = back
    const answer = await learnCode(tab)
    if (mine !== turn) return
    leaving = undefined
    if (answer === 'unreachable' && back) {
      goBack(back)
      return
    }
  }
  const to = currentAddress()
  const target = to === null ? null : r.resolve(to)
  if (notice) showGoneAt((target ?? r.currentRoute.value).fullPath)
  if (target !== null && (writing.length > 0 || !isAt(r.currentRoute.value, target))) {
    const entry = { to: target.fullPath }
    writing.push(entry)
    try {
      await r[how](target.fullPath)
    } finally {
      await nextTick()
      writing.splice(writing.indexOf(entry), 1)
    }
  }
  if (focus && mine === turn) focusContent()
}

function decided(): void {
  away.value = false
  undecided = false
  resolving = null
  fileLinkState.state = 'none'
  question = null
  waiting.value = false
  taken.value = false
  leaving = undefined
  stopStepping()
}

function stopStepping(): void {
  clearTimeout(stepTimer)
  stepping.value = false
}

function show(next: Layout, { how, picked = false, focus = false, back, after }: Showing = {}): void {
  const before = state.value
  const was = activeTab.value
  const partWas = partOf(before, next.current)
  put(next)
  decided()
  const now = activeTab.value
  if (!picked && was !== null && now !== null && tabKey(was) === tabKey(now)) return
  const samePart =
    partWas !== undefined &&
    (before.current === next.current || partWas.active !== partOf(next, next.current)?.active)
  void follow(how ?? (samePart ? 'push' : 'replace'), { focus, back, after })
}

export function usePart(id: PartId, after?: Promise<void>): void {
  if (id === state.value.current || !partOf(state.value, id)) return
  show({ ...state.value, current: id }, { after })
}

export function showTab(key: string): void {
  if (!partWith(state.value.root, key)) return
  pick++
  show(withCurrent(state.value, key), { picked: true })
}

function asAskedFor(found: Tab, tab: Tab): Tab {
  if (found.kind === 'diff' && tab.kind === 'diff') return found.from === tab.from ? found : tab
  if (found.kind !== 'file' || tab.kind !== 'file') return found
  return tab.line === undefined || tab.line === found.line ? found : { ...found, line: tab.line }
}

function withFound(l: Layout, found: Tab, tab: Tab): Layout {
  const key = tabKey(found)
  const next = asAskedFor(found, tab)
  return withCurrent(next === found ? l : withTabChanged(l, key, next), key)
}

function partFor(from: PartId | undefined): PartBox {
  const ids = partsIn(state.value.root).map((p) => p.id)
  const others = from !== undefined && ids.includes(from) ? ids.filter((id) => id !== from) : []
  return partOf(state.value, others.length > 0 ? latest(others) : state.value.current)!
}

function backFrom(tab: Tab): Back | undefined {
  if (isListed(tab)) return undefined
  const text = activeTab.value
  if (text === null || isSame(text, tab) || !hasText(text)) {
    return leaving && { ...leaving, picked: [...leaving.picked, tab] }
  }
  return { before: state.value, text, picked: [tab] }
}

function goBack({ before, text, picked }: Back): void {
  const back = openTabOf(text)
  if (!back || !hasText(back)) return
  const keys = picked.map(tabKey)
  let next = changeParts(state.value, (p) => {
    const active = partOf(before, p.id)?.active
    const wasPicked = p.active !== null && keys.includes(p.active)
    if (!wasPicked || !active || !p.tabs.some((t) => tabKey(t) === active)) return p
    return active === p.active ? p : { ...p, active }
  })
  for (const t of picked) {
    const isUnsaved = t.kind === 'file' && !!editOf(t.machine, t.path)?.status
    if (partWith(before.root, tabKey(t)) || isUnsaved) continue
    next = withoutTab(next, tabKey(t), latest)
  }
  put(withCurrent(next, tabKey(back)))
  decided()
}

function open(tab: Tab, from?: PartId): void {
  const mine = ++pick
  const goThere = () => {
    const found = openTabOf(tab)
    const part = partFor(from)
    const next = found
      ? withFound(state.value, found, tab)
      : withTab(state.value, tab, part.id, besideCurrent(part))
    show(next, { picked: true, focus: true, back: backFrom(found ?? tab) })
  }
  const openHere = () => {
    const shown = openTabOf(tab) ?? tab
    const text = activeTab.value
    const down = session.phase === 'unreachable' || hub.down
    if (
      !down ||
      isListed(shown) ||
      codeOfTab.has(codeKey(shown)) ||
      !hasText(text) ||
      isSame(text!, shown)
    ) {
      goThere()
      return
    }
    void learnCode(shown).then((answer) => {
      if (mine !== pick || lockState.locked) return
      if (answer !== 'unreachable' || !hasText(activeTab.value)) goThere()
    })
  }
  if (elsewhere === null || openTabOf(tab)) {
    openHere()
    return
  }
  void isElsewhere(elsewhere, tab, 'click').then((isTaken) => {
    if (mine === pick && !isTaken && !lockState.locked) openHere()
  })
}

export function openSession(m: MachineId, id: string): void {
  if (!router) return
  if (ui.rightDrawer) setRightDrawer(false)
  open(sessionTab(m, id))
}

export function openTerminal(m: MachineId, id: string): void {
  if (!router) return
  if (ui.rightDrawer) setRightDrawer(false)
  open(terminalTab(m, id))
}

export async function replaceSessionTab(
  m: MachineId,
  fromId: string,
  toId: string,
  { onlyInPlace = false }: { onlyInPlace?: boolean } = {},
): Promise<void> {
  if (!router) return
  const to = sessionTab(m, toId)
  const fromKey = tabKey(sessionTab(m, fromId))
  if (onlyInPlace && (activeTab.value === null || tabKey(activeTab.value) !== fromKey)) {
    if (partWith(state.value.root, fromKey)) put(withTabChanged(state.value, fromKey, to))
    return
  }
  if (ui.rightDrawer) setRightDrawer(false)
  const mine = ++pick
  if (elsewhere !== null && !openTabOf(to)) {
    const isTaken = await isElsewhere(elsewhere, to, 'click')
    if (mine !== pick || lockState.locked) return
    if (isTaken) {
      takeTab(fromKey)
      return
    }
  }
  const l = state.value
  const part = partOf(l, l.current)!
  const isOpen = openTabOf(to) !== null
  let next: Layout
  if (isOpen) next = withoutTab(l, fromKey, latest)
  else if (partWith(l.root, fromKey)) next = withTabChanged(l, fromKey, to)
  else next = withTab(l, to, part.id, besideCurrent(part))
  const active = activeTab.value
  show(withCurrent(next, tabKey(to)), {
    how: active !== null && tabKey(active) === fromKey ? 'replace' : undefined,
    picked: true,
    focus: true,
  })
}

export function openFile(m: MachineId, path: string, line?: number, from?: PartId): void {
  if (!router) return
  if (ui.rightDrawer) setRightDrawer(false)
  const tab: Tab = { kind: 'file', machine: m, path }
  open(line === undefined ? tab : { ...tab, line }, from)
}

export function openDiff(
  m: MachineId,
  root: string,
  { path, from }: { path: string; from: string | null },
  group: DiffGroup,
): void {
  if (!router) return
  if (ui.rightDrawer) setRightDrawer(false)
  open({ kind: 'diff', machine: m, root, path, from, group })
}

export function openTab(tab: Tab, line?: number): void {
  if (tab.kind === 'session') openSession(tab.machine, tab.id)
  else if (tab.kind === 'terminal') openTerminal(tab.machine, tab.id)
  else if (tab.kind === 'file') openFile(tab.machine, tab.path, line)
  else openDiff(tab.machine, tab.root, tab, tab.group)
}

let closeGuard: ((tab: Tab) => Promise<boolean>) | null = null
const closing = new Map<string, Promise<boolean>>()

export function setCloseGuard(fn: ((tab: Tab) => Promise<boolean>) | null): void {
  closeGuard = fn
  closing.clear()
}

function drop(keys: string[], notice = false): void {
  const before = state.value
  const was = activeTab.value
  const isCurrent = (key: string) => partWith(before.root, key)?.active === key
  const inOrder = [...keys.filter((k) => !isCurrent(k)), ...keys.filter(isCurrent)]
  const next = inOrder.reduce((l, key) => withoutTab(l, key, latest), before)
  if (next === before) return
  put(next)
  if (away.value && !undecided && next.current !== before.current) decided()
  const now = activeTab.value
  if ((was && tabKey(was)) !== (now && tabKey(now))) void follow('replace', { notice })
}

export function closeTab(key: string): Promise<boolean> {
  const tab = tabs.value.find((t) => tabKey(t) === key)
  if (!tab) return Promise.resolve(false)
  if (closeGuard === null) return Promise.resolve(takeTab(key) !== null)
  const before = closing.get(key)
  if (before) return before
  const asked: Promise<boolean> = closeGuard(tab)
    .then((may) => may && takeTab(key) !== null)
    .finally(() => {
      if (closing.get(key) === asked) closing.delete(key)
    })
  closing.set(key, asked)
  return asked
}

export function takeTab(key: string): Tab | null {
  const tab = tabs.value.find((t) => tabKey(t) === key) ?? null
  if (tab) drop([key])
  return tab
}

export function insertTab(tab: Tab, to: Target | null): void {
  const found = openTabOf(tab)
  if (found) {
    showTab(tabKey(found))
    return
  }
  const l = state.value
  const target = to === null ? undefined : partOf(l, to.part)
  const arrived = question !== null && isSame(question.tab, tab)
  let next: Layout
  if (to && target && 'side' in to) {
    next = withPart(l, tab, target.id, to.side, newId())
  } else {
    const part = target ?? partOf(l, l.current)!
    const index = target && to && 'index' in to ? to.index : undefined
    next = withTab(l, tab, part.id, index ?? (arrived ? besideBefore(part) : besideCurrent(part)))
  }
  if (!arrived) {
    show(next, { how: 'push' })
    return
  }
  const code = codeOfTab.get(codeKey(question!.tab))
  if (code !== undefined) codeOfTab.set(codeKey(tab), code)
  put(next)
  decided()
}

function withTabMoved(l: Layout, key: string, to: Target, made: PartId): Layout {
  const from = partWith(l.root, key)
  const target = partOf(l, to.part)
  if (!from || !target) return l
  const tab = from.tabs.find((t) => tabKey(t) === key)!
  if ('side' in to) {
    if (from === target && from.tabs.length === 1) return l
    return withPart(withoutTab(l, key, latest), tab, target.id, to.side, made)
  }
  if (from !== target) {
    const index = to.index ?? besideCurrent(target)
    return withTab(withoutTab(l, key, latest), tab, target.id, index)
  }
  if (to.index === undefined && from.active === key) return l
  const rest = from.tabs.filter((t) => t !== tab)
  const at = to.index ?? rest.findIndex((t) => tabKey(t) === from.active) + 1
  const index = Math.max(0, Math.min(at, rest.length))
  const moved = [...rest.slice(0, index), tab, ...rest.slice(index)]
  return changeParts(l, (p) => (p === from ? { ...p, tabs: moved } : p))
}

export function moveTab(key: string, to: Target): void {
  const l = state.value
  const next = withTabMoved(l, key, to, nextId())
  if (next === l) return
  if ('side' in to || partWith(l.root, key)!.id !== to.part) show(next)
  else put(next)
}

export function rectAfterMove(key: string | null, to: Target, size: Size): Rect | null {
  const l = state.value
  const made = nextId()
  let next = l
  if (key !== null) next = withTabMoved(l, key, to, made)
  else if ('side' in to) next = withPart(l, sessionTab('local', ''), to.part, to.side, made)
  const { parts: rects } = rectsOf(next.root, size)
  return rects.get(made) ?? rects.get(to.part) ?? null
}

export function restoreLayout(next: Layout): void {
  show(next, { how: 'replace', picked: true })
}

export function resizeSplit(path: number[], index: number, delta: number, box: Size): void {
  const next = withDividerMoved(state.value, path, index, delta, box)
  if (next !== state.value) put(next)
}

export function fullPathOf(tab: CodedTab): string {
  return tab.kind === 'file' ? tab.path : joinPath(tab.machine, tab.root, tab.path)
}

export function tabLabel(tab: Tab): { title: string; detail: string | null } {
  if (tab.kind === 'session') {
    const s = sessionsOf(tab.machine).sessions?.find((x) => x.id === tab.id)
    return { title: s ? titleOf(s) : texts.loading, detail: null }
  }
  if (tab.kind === 'terminal') {
    return { title: terminalOf(tab.machine, tab.id)?.name ?? texts.loading, detail: null }
  }
  const title = baseName(tab.machine, tab.path)
  const detail: string[] = []
  const full = fullPathOf(tab)
  const key = pathKey(tab.machine, full)
  const twin = tabs.value.some(
    (t) =>
      !isListed(t) &&
      t.kind === tab.kind &&
      pathKey(t.machine, fullPathOf(t)) !== key &&
      baseName(t.machine, t.path) === title,
  )
  const parent = twin ? parentOf(tab.machine, full) : null
  if (parent !== null) detail.push(baseName(tab.machine, parent))
  if (tab.machine !== 'local') detail.push(machineOf(tab.machine)?.name ?? tab.machine)
  return { title, detail: detail.length > 0 ? detail.join(' · ') : null }
}

export function closeGoneSession(r: Router, m: MachineId, id: string, notice: boolean): void {
  closeGone(r, sessionTab(m, id), notice)
}

function closeGone(r: Router, tab: ListedTab, notice: boolean): void {
  if (r === router && r.currentRoute.value.fullPath !== lastRoute?.fullPath) sync(r)
  drop([tabKey(tab)], notice)
  const here = listedTabAt(r.currentRoute.value)
  if (!away.value || here === null || !isSame(here, tab)) return
  decided()
  void follow('replace', { notice })
}

const signedOut = () => session.phase === 'ready' && !session.signedIn
const ready = () => session.phase === 'ready' && session.signedIn && !lockState.locked

type Start = { window: string; layout?: Layout | null }
let start: Start = { window: '' }
export function setTabsStart(s: Start): void {
  start = s
}

export function renameWindow(window: string, keep: boolean): void {
  start = { window }
  if (!keep) {
    turn++
    pick++
    writing.length = 0
    popped = null
    put(oneEmptyPart(newId()))
    decided()
    away.value = true
    lastRoute = null
    if (router !== null) sync(router)
  }
  if (router !== null && !signedOut()) write()
}

/** What was stored without a version: tabs in one part. */
function asOnePart(saved: Record<string, unknown>): Layout {
  const kept: Tab[] = []
  for (const x of Array.isArray(saved.tabs) ? saved.tabs : []) {
    const t = asTab(x)
    if (t && !kept.some((k) => tabKey(k) === tabKey(t))) kept.push(t)
  }
  const active = kept.map(tabKey).find((key) => key === saved.active) ?? null
  return changeParts(oneEmptyPart(newId()), (p) => ({ ...p, tabs: kept, active }))
}

function readSaved(storage: () => Storage, key: string): Layout | null {
  let saved: unknown
  try {
    saved = JSON.parse(storage().getItem(key) ?? 'null')
  } catch {
    return null
  }
  if (typeof saved !== 'object' || saved === null) return null
  const fields = saved as Record<string, unknown>
  if (!('v' in fields)) return asOnePart(fields)
  return fields.v === 2 && fields.window === start.window ? readLayout(fields.layout) : null
}

export function takeTabsLast(): Layout | null {
  const last = readSaved(() => localStorage, TABS_LAST_KEY)
  try {
    localStorage.removeItem(TABS_LAST_KEY)
  } catch {
  }
  return last
}

function write(): void {
  const { window } = start
  try {
    sessionStorage.setItem(TABS_KEY, JSON.stringify({ v: 2, layout: state.value, window }))
    if (window !== '') return
    const active = activeTab.value && tabKey(activeTab.value)
    localStorage.setItem(TABS_LAST_KEY, JSON.stringify({ tabs: tabs.value, active }))
  } catch {
    // Storage throws when it is full, or not allowed (private mode).
  }
}

function forget(): void {
  try {
    sessionStorage.removeItem(TABS_KEY)
    localStorage.removeItem(TABS_LAST_KEY)
  } catch {
  }
}

function goToSaved(r: Router): void {
  let done = false
  let stop: WatchStopHandle | undefined
  const end = () => {
    done = true
    stop?.()
  }
  stop = watch(
    () => [ready(), r.currentRoute.value.path] as const,
    ([ok, at]) => {
      if (done || (at === '/' && !ok)) return
      end()
      if (at !== '/' || !away.value || partOf(state.value, currentPart.value)?.active === null) return
      decided()
      void follow('replace')
    },
    { immediate: true },
  )
  if (done) stop()
}

function presence(t: Tab): string {
  if (gone(t)) return 'gone'
  return isListed(t) && listOf(t) === null ? 'unknown' : 'there'
}

function isStripped(from: RouteLocationNormalizedLoaded, to: RouteLocationNormalizedLoaded): boolean {
  const left = Object.keys(to.query)
  return (
    from.path === to.path &&
    from.query.line === to.query.line &&
    left.length < Object.keys(from.query).length &&
    left.every((k) => to.query[k] === from.query[k])
  )
}

function look(route: RouteLocationNormalizedLoaded): void {
  const from = lastRoute
  if (route.fullPath === from?.fullPath) return
  lastRoute = route
  const pop = popped
  popped = null
  if (writing.some((w) => w.to === route.fullPath)) return
  if (from !== null && isStripped(from, route)) return
  cameBy = pop?.to === route.fullPath ? pop.step : 0
  turn++
  pick++
  wasAway = away.value
  beside = activeTab.value && tabKey(activeTab.value)
  decided()
  away.value = true
  undecided = true
}

function sync(r: Router): void {
  const route = r.currentRoute.value
  look(route)
  if (signedOut()) return
  const fromNotice = route.query.from === 'notification'
  const m = selectedMachine(route)
  const here = listedTabAt(route)
  const isHere = (t: Tab) => here !== null && tabKey(t) === tabKey(here)
  const back = lockState.returnedFromLock
  const saysGone = back && here?.kind === 'session'
  const goneTabs = tabs.value.filter((t) => gone(t) && !(fromNotice && isHere(t)))
  const hereGone = goneTabs.some(isHere)
  drop(goneTabs.map(tabKey), saysGone && hereGone)
  if (hereGone) closeGone(r, here!, saysGone)
  if (back && (listOf(here ?? sessionTab(m, '')) !== null || machineGone(m))) {
    if (here !== null && !fromNotice && gone(here)) closeGone(r, here, saysGone)
    lockState.returnedFromLock = false
  }
  if (undecided) settle(r, route)
}

function settle(r: Router, route: RouteLocationNormalizedLoaded): void {
  if (typeof route.params.code === 'string') {
    const tab = tabAt(r, route, route.params.code)
    if (tab) reach(r, tab)
    return
  }
  const tab = listedTabAt(route)
  if (tab === null) {
    undecided = false
    return
  }
  if (!gone(tab)) {
    reach(r, tab)
    return
  }
  question = null
  waiting.value = false
}

function reach(r: Router, tab: Tab): void {
  if (openTabOf(tab)) {
    arriveAt(tab)
    return
  }
  if (cameBy !== 0 && skipInHistory?.(tab)) {
    stepOver(r, cameBy)
    return
  }
  if (elsewhere === null || cameBy !== 0) {
    arriveAt(tab)
    return
  }
  if (question !== null || !ready()) return
  const mine = { tab }
  question = mine
  waiting.value = true
  void isElsewhere(elsewhere, tab, 'address').then((isTaken) => {
    if (question !== mine) return
    question = null
    waiting.value = false
    if (isTaken) {
      undecided = false
      taken.value = true
    } else if (!lockState.locked) {
      arriveAt(tab)
    }
  })
}

function arriveAt(tab: Tab): void {
  const l = state.value
  const found = openTabOf(tab)
  const part = partOf(l, l.current)!
  put(found ? withFound(l, found, tab) : withTab(l, tab, part.id, besideBefore(part)))
  decided()
}

function stepOver(r: Router, step: -1 | 1): void {
  decided()
  away.value = wasAway
  stepping.value = true
  stepTimer = setTimeout(() => {
    stopStepping()
    void follow('replace')
  }, STEP_MS)
  r.go(step)
}

function lineOf(route: RouteLocationNormalizedLoaded): number | undefined {
  const q = route.query.line
  return typeof q === 'string' && /^[1-9]\d*$/.test(q) ? Number(q) : undefined
}

function tabAt(r: Router, route: RouteLocationNormalizedLoaded, code: string): CodedTab | null {
  const m = typeof route.params.machine === 'string' ? route.params.machine : 'local'
  if (machineGone(m)) return null
  const known = fileOfCode.get(code)
  if (known === undefined) {
    if (resolving !== code && ready()) resolve(r, code)
    return null
  }
  if (known.machine !== m) {
    linkGone()
    return null
  }
  const tab = tabOfLink(known)
  if (tab.kind === 'diff') {
    codeOfTab.set(codeKey(tab), code)
    return tab
  }
  const line = lineOf(route)
  codeOfTab.set(tabKey(fileTabOf(m, known.path) ?? tab), code)
  return line === undefined ? tab : { ...tab, line }
}

function linkGone(): void {
  undecided = false
  fileLinkState.state = 'gone'
}

function resolve(r: Router, code: string): void {
  resolving = code
  fileLinkState.state = 'resolving'
  resolveFileLink(code).then(
    (file) => {
      if (resolving !== code) return
      resolving = null
      fileOfCode.set(code, file)
      sync(r)
    },
    (e: unknown) => {
      if (resolving !== code) return
      resolving = null
      if (!(e instanceof Unreachable)) linkGone()
    },
  )
}

export const replacedTabs = ref(0)

type Moved = (m: MachineId, from: string, to: string) => void
const movedListeners = new Set<Moved>()
export function onFilesMoved(fn: Moved): () => void {
  movedListeners.add(fn)
  return () => movedListeners.delete(fn)
}
function filesMoved(m: MachineId, from: string, to: string): void {
  retargetEdits(m, from, to)
  for (const fn of [...movedListeners]) fn(m, from, to)
}

export async function retargetFiles(m: MachineId, from: string, to: string): Promise<void> {
  retargetDrafts(m, from, to)
  const moving = tabs.value.flatMap((t) => {
    if (t.kind !== 'file' || t.machine !== m) return []
    const path = movedPath(m, t.path, from, to)
    return path === null ? [] : [{ tab: t, path }]
  })
  if (moving.length === 0) {
    filesMoved(m, from, to)
    return
  }
  let codes: string[]
  try {
    codes = await Promise.all(moving.map((x) => encodeFileLink(m, x.path)))
  } catch {
    return
  }
  await saveBeforeRetarget(m, from, to)
  retargetFileTabs(m, from, to)
  filesMoved(m, from, to)
  const moved = new Map<string, FileOf>()
  const oldCodes = new Map<string, string>()
  moving.forEach(({ tab: before, path }, i) => {
    const key = tabKey(before)
    const tab = tabs.value.find((t) => tabKey(t) === key)
    if (tab?.kind !== 'file') return
    const next: FileOf = { ...tab, path }
    moved.set(key, next)
    const old = codeOfTab.get(key)
    codeOfTab.delete(key)
    if (old !== undefined) oldCodes.set(key, old)
    remember(codes[i]!, next)
  })
  const taken = new Map([...moved].map(([key, t]) => [pathKey(m, t.path), key]))
  const replacing = (t: Tab) =>
    t.kind === 'file' && t.machine === m && !moved.has(tabKey(t))
      ? taken.get(pathKey(m, t.path))
      : undefined
  const was = activeTab.value
  const inPlace = was === null ? undefined : replacing(was)
  let next = state.value
  for (const t of tabs.value) {
    const by = replacing(t)
    if (by === undefined) continue
    replacedTabs.value++
    const key = tabKey(t)
    next = changeParts(next, (p) =>
      p.active === key && p.tabs.some((x) => tabKey(x) === by) ? { ...p, active: by } : p,
    )
    next = withoutTab(next, key, latest)
  }
  if (inPlace !== undefined) next = withCurrent(next, inPlace)
  for (const [key, t] of moved) next = withTabChanged(next, key, t)
  if (beside !== null && moved.has(beside)) beside = tabKey(moved.get(beside)!)
  if (next !== state.value) put(next)
  const activeWas = was && tabKey(was)
  const current = inPlace ?? (activeWas !== null && moved.has(activeWas) ? activeWas : undefined)
  for (const [key, old] of oldCodes) {
    if (key === activeWas) fileOfCode.set(old, { machine: m, path: moved.get(key)!.path })
    else fileOfCode.delete(old)
  }
  if (current === undefined) return
  await follow('replace')
  const old = oldCodes.get(activeWas!)
  if (old !== undefined) fileOfCode.delete(old)
}

export function startTabs(r: Router): void {
  router = r
  lastRoute = null
  popped = null
  writing.length = 0
  used.clear()
  askedCodes.clear()
  forgetCodes()
  watch(
    () => lockState.locked || !session.signedIn,
    (out) => {
      if (out) forgetCodes()
    },
    { immediate: true },
  )
  const own = start.layout === undefined ? readSaved(() => sessionStorage, TABS_KEY) : null
  const saved =
    start.layout === undefined
      ? (own ?? (start.window === '' ? readSaved(() => localStorage, TABS_LAST_KEY) : null))
      : start.layout
  put(saved ?? oneEmptyPart(newId()))
  watch(
    signedOut,
    (out) => {
      if (!out) return
      turn++
      pick++
      put(oneEmptyPart(newId()))
      decided()
      away.value = true
      forget()
    },
    { immediate: true },
  )
  watch(
    () => {
      const route = r.currentRoute.value
      const here = listedTabAt(route)
      return [
        route.fullPath,
        signedOut(),
        ready(),
        lockState.returnedFromLock,
        machinesState.loaded,
        machinesState.order.join('\u0000'),
        sessionsOf(selectedMachine(route)).sessions === null,
        here === null ? '' : presence(here),
        ...tabs.value.map((t) => `${tabKey(t)}=${presence(t)}`),
      ].join('\u0001')
    },
    () => sync(r),
    { immediate: true },
  )
  watch(
    () => tabs.value.flatMap((t) => (t.kind === 'session' ? [{ machine: t.machine, id: t.id }] : [])),
    (kept) => setKeptConversations(kept),
    { immediate: true },
  )
  watch(
    [state, activeTab],
    () => {
      if (!signedOut()) write()
    },
  )
  if (start.window !== '' && !signedOut()) write()
  if (own === null && saved !== null && r.currentRoute.value.path === '/') goToSaved(r)
  const stopListening = r.options.history.listen((to, _from, { direction }) => {
    const step = direction === 'back' ? -1 : direction === 'forward' ? 1 : 0
    popped = step === 0 ? null : { to: r.resolve(to).fullPath, step }
  })
  onScopeDispose(() => {
    stopListening()
    if (router !== r) return
    router = null
    turn++
    pick++
    decided()
  })
}
