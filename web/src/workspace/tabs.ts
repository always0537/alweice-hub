// The main area's tabs (PRD-37): conversations and files, in the parts the main area is split into
// (PRD-42, parts.ts), each part with its own tabs and its own current one. The part used last is the
// current part, and its current tab is the current tab of the window.
//
// What is open and current is kept here, and the address follows the current tab: `push` for a
// tab opened or another tab of a part, so going back and forward moves between the tabs visited;
// `replace` when only the part changed, or when the tab the address had is gone. The address is
// looked at only when somebody else changed it (typed, back and forward, a notification): then its
// tab is made the current one, opened next to the one current before when it is not open (also
// when going back to a tab closed since). A list read again never brings the address's tab back.
// An address with no tab (`/`, a file link that no longer works, a conversation not on the list)
// leaves every part as it is and has no current tab, until one is picked.
//
// A conversation's tab closes when its machine's list no longer has it (deleted, or its agent
// removed); every tab of a machine closes when the machine is removed. When that is the current
// tab, the tab on its right, else its left, takes its place, as closing it would
// (`closeGoneSession`): the one way the page leaves a conversation that is gone, also coming back
// from the lock and opening one from a notification (swBridge.ts), which say so (gone.ts). A part
// left without tabs goes, and the part used last before it is the current one; the only part stays.
//
// A file's address holds the core's code for its machine and path (`/files/<code>`,
// `/m/<machine>/files/<code>`), never the path itself, so the history has no file names: the
// path is asked for (`resolveFileLink`) when an address is opened, and a code is asked for
// (`encodeFileLink`) when a tab is gone to. The tab does not wait for its code: while there is
// none, or when it cannot be had, the address stays at the one before. Only a text being edited is
// gone back to when the Hub cannot be reached for the code: on any other tab the page would be
// "Can't reach" and nothing else, with no way back to it. The codes learnt are kept in
// memory until locking or signing out. A file's tab never closes because the file is gone; its tab
// says so (FileTab).
//
// Another window may have a tab that is asked for here: before one opens, `setElsewhere`'s answer is
// waited for, and going back and forward steps over the addresses `setSkipInHistory` names. This
// file knows nothing of other windows, and without the two nothing is waited for.
//
// Each browser window keeps its own parts (sessionStorage, so loading the page again restores
// them). On phones and tablets its tabs are also written to localStorage on every change, where a
// new window starts from, all in one part, going to the tab that was current there; elsewhere a new
// window is told what it starts from (`setTabsStart`). Signing out forgets both.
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
import { encodeFileLink, resolveFileLink } from '../files/api'
import { retargetDrafts } from '../files/edit/drafts'
import { editOf, retargetEdits, saveBeforeRetarget } from '../files/edit/edits'
import { hub } from '../files/edit/reach'
import { hasText } from '../files/edit/tabEdits'
import { retargetFileTabs } from '../files/fileTabs'
import { baseName, movedPath, parentOf, pathKey } from '../files/path'
import { showGoneAt } from '../gone'
import { lockState } from '../lock'
import { machineOf, machinesState } from '../machines'
import { sessionPath } from '../paths'
import { onConversation, selectedMachine, selectedSessionId } from '../selected'
import { session } from '../session'
import { sessionsOf, titleOf } from '../sessions'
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

export type Tab =
  | { kind: 'session'; machine: MachineId; id: string }
  /** `mode` only for a Markdown or html file being edited; without it the file is viewed. */
  | { kind: 'file'; machine: MachineId; path: string; line?: number; mode?: 'edit' }
type FileOf = Tab & { kind: 'file' }

export type FileMode = 'view' | 'edit'

export interface PartView {
  id: PartId
  tabs: readonly Tab[]
  active: Tab | null
}

/**
 * Where a tab goes: in a part, as its `index`th once the tab itself is taken out (left out: on
 * the right of the current one there), or in a new part on one side of a part.
 */
export type Target = { part: PartId; index?: number } | { part: PartId; side: Side }

/** This window's parts, as `{v: 2, layout, window}` (sessionStorage). */
export const TABS_KEY = 'alweice-hub-tabs'
/** The tabs of the window changed last, as `{tabs, active}`, where a new one starts (localStorage). */
export const TABS_LAST_KEY = 'alweice-hub-tabs-last'

const state = shallowRef<Layout>(oneEmptyPart('a1'))
/** Never changed in place: what did not change is the same object as before. */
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

/** The parts, the one made first first: a part keeps its place whatever is split around it. */
export const parts: ComputedRef<PartView[]> = computed(() =>
  partsIn(state.value.root)
    .sort((a, b) => numberOf(a.id) - numberOf(b.id))
    .map(viewOf),
)
export const currentPart: Readonly<Ref<PartId>> = computed(() => state.value.current)

/** Every open tab, part after part. The same array until one of them changes. */
export const tabs: ComputedRef<readonly Tab[]> = computed<readonly Tab[]>((before) => {
  const now = parts.value.flatMap((p) => p.tabs)
  return before?.length === now.length && now.every((t, i) => t === before[i]) ? before : now
})

/** The address has no tab, or it is not known yet which: no tab is the current one. */
const away = ref(false)
/** The current part's current tab; `null` when it has none, or the address has no tab. */
export const activeTab: ComputedRef<Tab | null> = computed(() =>
  away.value ? null : (parts.value.find((p) => p.id === currentPart.value)?.active ?? null),
)

// The router `startTabs` follows; `null` until App is set up.
let router: Router | null = null
// The address the watch saw last.
let lastRoute: RouteLocationNormalizedLoaded | null = null
// Somebody changed the address, and which tab it stands for is still to be settled (`settle`).
let undecided = false
// The current tab's key before that: the address's tab opens on its right.
let beside: string | null = null
// The addresses on their way that were written here: arriving there is nobody else's doing.
const writing: { to: string }[] = []
// Goes up when what the address is to be changes: one still waited for no longer counts.
let turn = 0
/** A text being edited that was left for files whose codes are still asked for, oldest first. */
type Back = { before: Layout; text: Tab; picked: FileOf[] }
let leaving: Back | undefined
// Goes up when the user picks a tab: one picked before and still asked about is not opened.
let pick = 0
// The address's tab while another window is asked about it.
let question: { tab: Tab } | null = null
// The last back or forward, until its address is seen; and which way led to the address (0: neither).
let popped: { to: string; step: -1 | 1 } | null = null
let cameBy: -1 | 0 | 1 = 0
// Whether the address before had no tab either, to go on from when this one is stepped over.
let wasAway = false
let stepTimer: ReturnType<typeof setTimeout> | undefined
/** How long the next address may take to come after a step before there is taken to be none. */
const STEP_MS = 300
// The number of the part made last, and when each was used last.
let lastId = 1
const used = new Map<PartId, number>()
let uses = 0

const waiting = ref(false)
/** Another window is asked about the address's tab, which opens here only once it answered. */
export const waitingElsewhere: Readonly<Ref<boolean>> = waiting
/** Another window kept the address's tab. */
const taken = ref(false)
const stepping = ref(false)
/** The address is one being stepped over: it is not to be shown. */
export const steppingOver: Readonly<Ref<boolean>> = stepping

/** A file address being opened: its code being read, or a code that no longer works. */
export const fileLinkState = reactive({ state: 'none' as 'none' | 'resolving' | 'gone' })
/** The address is a file's, whatever became of it. */
export const onFileAddress = (): boolean => typeof lastRoute?.params.code === 'string'
// The codes learnt, both ways: by a file tab's key, and what each code is.
const codeOfTab = new Map<string, string>()
const fileOfCode = new Map<string, { machine: MachineId; path: string }>()
// The codes being asked for, by the tab's key, and the code whose path is: each is asked once.
const askedCodes = new Map<string, Promise<CodeAnswer>>()
let resolving: string | null = null

function remember(code: string, tab: FileOf): void {
  codeOfTab.set(tabKey(tab), code)
  fileOfCode.set(code, { machine: tab.machine, path: tab.path })
}

function forgetCodes(): void {
  codeOfTab.clear()
  fileOfCode.clear()
  resolving = null
}

const sessionTab = (m: MachineId, id: string): Tab => ({ kind: 'session', machine: m, id })

/** The address shows conversation `id` of machine `m`. */
function onSession(route: RouteLocationNormalizedLoaded, m: MachineId, id: string): boolean {
  return onConversation(route) && selectedMachine(route) === m && selectedSessionId(route) === id
}

/**
 * The conversation the main area shows: the address's, unless another tab is the current one (the
 * address may be behind, and stays so when the code of the file shown cannot be had) or another
 * window has it, or may have.
 */
export function shownSession(
  route: Pick<RouteLocationNormalizedLoaded, 'path' | 'params'>,
): { machine: MachineId; id: string } | null {
  const id = selectedSessionId(route)
  if (id === null) return null
  const machine = selectedMachine(route)
  const tab = activeTab.value
  const other = tab !== null && tabKey(tab) !== tabKey(sessionTab(machine, id))
  const notHere = other || waiting.value || taken.value || stepping.value
  // Without App nobody keeps the current tab in step with the address.
  return notHere && router !== null ? null : { machine, id }
}

/** The parts on the page: on a narrow screen only the current one. */
export const partsInView: ComputedRef<PartView[]> = computed(() =>
  narrowScreen.value ? parts.value.filter((p) => p.id === currentPart.value) : parts.value,
)

/** The current tab of each part on the page; the current part has none while the address has none. */
export function tabsInView(): Tab[] {
  return partsInView.value.flatMap((p) => {
    const tab = p.id === currentPart.value ? activeTab.value : p.active
    return tab ? [tab] : []
  })
}

/** The conversations the parts show: none in the current part while its tab may be another window's. */
export function shownInParts(): (Tab & { kind: 'session' })[] {
  // Without App nobody keeps the current tab in step with the address.
  if (router === null) return []
  const unsettled = waiting.value || stepping.value ? activeTab.value : null
  return tabsInView().filter((t) => t.kind === 'session' && t !== unsettled) as (Tab & {
    kind: 'session'
  })[]
}

/** Another machine that is known not to be there any more. */
function machineGone(m: MachineId): boolean {
  return m !== 'local' && machinesState.loaded && !machinesState.order.includes(m)
}

/** A tab whose conversation or machine is known to be gone. A file is never gone here. */
function gone(t: Tab): boolean {
  if (machineGone(t.machine)) return true
  if (t.kind === 'file') return false
  const listed = sessionsOf(t.machine).sessions
  return listed !== null && !listed.some((s) => s.id === t.id)
}

/** Whether a file's code is known by now, and if not, whether the core said no or nothing. */
type CodeAnswer = 'known' | 'refused' | 'unreachable'

/** Learns the code of a file's tab from the core. */
function learnCode(t: FileOf): Promise<CodeAnswer> {
  const key = tabKey(t)
  const before = askedCodes.get(key)
  if (before) return before
  const asked: Promise<CodeAnswer> = encodeFileLink(t.machine, t.path)
    .then(
      (code): CodeAnswer => {
        remember(code, t)
        return 'known'
      },
      // Can't reach the core: the app says so already. A refusal: the tab has no address.
      (e: unknown): CodeAnswer => (e instanceof Unreachable ? 'unreachable' : 'refused'),
    )
    .finally(() => {
      if (askedCodes.get(key) === asked) askedCodes.delete(key)
    })
  askedCodes.set(key, asked)
  return asked
}

/** The address of the current tab, `/` when there is none; `null` for a file whose code is not known. */
function currentAddress(): string | null {
  const t = activeTab.value
  if (t === null) return '/'
  if (t.kind === 'session') return sessionPath(t.machine, t.id)
  const code = codeOfTab.get(tabKey(t))
  if (code === undefined) return null
  const path =
    t.machine === 'local' ? `/files/${code}` : `/m/${encodeURIComponent(t.machine)}/files/${code}`
  return t.line === undefined ? path : `${path}?line=${t.line}`
}

/** The open tab of file `path` of machine `m`, however its path is spelled there. */
function fileTabOf(m: MachineId, path: string): FileOf | null {
  const key = pathKey(m, path)
  const found = tabs.value.find((t) => t.kind === 'file' && pathKey(t.machine, t.path) === key)
  return (found as FileOf | undefined) ?? null
}

/** Whether both are of the same conversation or file, however its path is spelled. */
export function isSame(a: Tab, b: Tab): boolean {
  if (a.kind === 'file' && b.kind === 'file') {
    return pathKey(a.machine, a.path) === pathKey(b.machine, b.path)
  }
  return tabKey(a) === tabKey(b)
}

/** The open tab of what `tab` shows. */
const openTabOf = (tab: Tab): Tab | null => tabs.value.find((t) => isSame(t, tab)) ?? null

type Elsewhere = (tab: Tab, line: number | undefined, how: 'click' | 'address') => Promise<boolean>
let elsewhere: Elsewhere | null = null
let skipInHistory: ((tab: Tab) => boolean) | null = null

/**
 * `fn` is asked before a tab this window does not have opens, and the tab waits for the answer.
 * `click`: by `openSession`, `openFile` or `replaceSessionTab`; `address`: by an address (the page loaded, one typed, a
 * notification), but not by going back or forward. `true`: it was seen to (another window has it, or
 * it was put in here meanwhile), and nothing opens. The address of the page loaded is asked about
 * only when this is called before `startTabs`.
 */
export function setElsewhere(fn: Elsewhere | null): void {
  elsewhere = fn
}

/** `fn` says whether going back or forward steps over the address of a tab not open here. */
export function setSkipInHistory(fn: ((tab: Tab) => boolean) | null): void {
  skipInHistory = fn
}

async function isElsewhere(ask: Elsewhere, tab: Tab, how: 'click' | 'address'): Promise<boolean> {
  try {
    return await ask(tab, tab.kind === 'file' ? tab.line : undefined, how)
  } catch {
    // Nobody could be asked: it opens here.
    return false
  }
}

/** Puts `next` in place; its current part is the one used last. */
function put(next: Layout): void {
  for (const p of partsIn(next.root)) lastId = Math.max(lastId, numberOf(p.id))
  used.set(next.current, ++uses)
  state.value = next
}

const nextId = (): PartId => `a${lastId + 1}`
const newId = (): PartId => `a${++lastId}`

/** The part used last of `ids`. */
const latest = (ids: PartId[]): PartId =>
  ids.reduce((a, b) => ((used.get(b) ?? 0) > (used.get(a) ?? 0) ? b : a))

const partOf = (l: Layout, id: PartId) => partsIn(l.root).find((p) => p.id === id)

/** `l` with the tab `key` replaced by `next`, at the same place. */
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

/** Where a new tab goes in `part`: on the right of its current one, last when it shows none. */
function besideCurrent(part: PartBox): number {
  if (away.value && part.id === state.value.current) return part.tabs.length
  const at = part.tabs.findIndex((t) => tabKey(t) === part.active)
  return at < 0 ? part.tabs.length : at + 1
}

/** The same for the address's tab: beside the one that was current before the address changed. */
function besideBefore(part: PartBox): number {
  const at = part.tabs.findIndex((t) => tabKey(t) === beside)
  return at < 0 ? part.tabs.length : at + 1
}

/** Whether the tab of a Markdown or html file shows it laid out or in the editor. */
export function fileModeOf(m: MachineId, path: string): FileMode {
  return fileTabOf(m, path)?.mode ?? 'view'
}

/** Switches the file's tab, which remembers it; does nothing when no tab shows the file. */
export function setFileMode(m: MachineId, path: string, mode: FileMode): void {
  const tab = fileTabOf(m, path)
  if (tab === null || (tab.mode ?? 'view') === mode) return
  const { mode: _, ...rest } = tab
  put(withTabChanged(state.value, tabKey(tab), mode === 'edit' ? { ...rest, mode } : rest))
}

type How = 'push' | 'replace'
/**
 * `how` the address follows, when it is not to be told from what changed. `picked`: a tab was
 * asked for by name, so the address is tried again also when that tab was the current one already.
 * `back`: where to go back to when the core cannot be reached for the address. `after`: what the
 * address waits for.
 */
type Showing = {
  how?: How
  picked?: boolean
  focus?: boolean
  back?: Back
  after?: Promise<void>
}
type Following = Pick<Showing, 'focus' | 'back' | 'after'> & { notice?: boolean }

/** Whether `route` is `target`, whatever else its query holds. */
const isAt = (route: RouteLocationNormalizedLoaded, target: { path: string; query: object }) =>
  route.path === target.path && route.query.line === (target.query as { line?: string }).line

/**
 * Brings the address to the current tab, unless it is there; `notice`: saying there that a
 * conversation is gone. A file's code may have to be asked for first; when it cannot be had the
 * address stays. Before that wait nothing is waited for.
 */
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
  if (tab?.kind === 'file' && currentAddress() === null) {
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
  // On its way elsewhere, it has to be called back even from where it still is.
  if (target !== null && (writing.length > 0 || !isAt(r.currentRoute.value, target))) {
    const entry = { to: target.fullPath }
    writing.push(entry)
    try {
      await r[how](target.fullPath)
    } finally {
      // The watch that is to find it here runs before the next tick.
      await nextTick()
      writing.splice(writing.indexOf(entry), 1)
    }
  }
  if (focus && mine === turn) focusContent()
}

/** The current tab is no longer the address's to say. */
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

/** Shows what `next` has current, and the address follows. */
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

/**
 * The user is using part `id`. The address waits for `after`, and for nothing once another tab is
 * gone to meanwhile: then it never was the one of this part's current tab.
 */
export function usePart(id: PartId, after?: Promise<void>): void {
  if (id === state.value.current || !partOf(state.value, id)) return
  show({ ...state.value, current: id }, { after })
}

/** Makes the tab the current one of its part, and that part the current one. */
export function showTab(key: string): void {
  if (!partWith(state.value.root, key)) return
  pick++
  show(withCurrent(state.value, key), { picked: true })
}

/** `l` with the tab found open for `tab` current, at the line `tab` asks for when it does. */
function withFound(l: Layout, found: Tab, tab: Tab): Layout {
  const line = tab.kind === 'file' ? tab.line : undefined
  const key = tabKey(found)
  if (found.kind !== 'file' || line === undefined || found.line === line) return withCurrent(l, key)
  return withCurrent(withTabChanged(l, key, { ...found, line }), key)
}

/** The part a tab picked in part `from` opens in: another one when there is, else the current. */
function partFor(from: PartId | undefined): PartBox {
  const ids = partsIn(state.value.root).map((p) => p.id)
  const others = from !== undefined && ids.includes(from) ? ids.filter((id) => id !== from) : []
  return partOf(state.value, others.length > 0 ? latest(others) : state.value.current)!
}

/** What to go back to on picking `tab` now, should the core not be reached for its address. */
function backFrom(tab: Tab): Back | undefined {
  if (tab.kind !== 'file') return undefined
  const text = activeTab.value
  // The text left before, when nothing is known yet of the file picked since.
  if (text === null || isSame(text, tab) || !hasText(text)) {
    return leaving && { ...leaving, picked: [...leaving.picked, tab] }
  }
  return { before: state.value, text, picked: [tab] }
}

/** Goes back to the text left, unless it is gone; the tabs opened since then go again. */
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
    // Words typed into it meanwhile would go with it.
    if (partWith(before.root, tabKey(t)) || editOf(t.machine, t.path)?.status) continue
    next = withoutTab(next, tabKey(t), latest)
  }
  put(withCurrent(next, tabKey(back)))
  decided()
}

/** Goes to the tab of what `tab` shows, or opens it, unless another window sees to it. */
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
      shown.kind !== 'file' ||
      codeOfTab.has(tabKey(shown)) ||
      !hasText(text) ||
      isSame(text!, shown)
    ) {
      goThere()
      return
    }
    // Known not to answer: the text stays on screen while that is found out again.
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

/**
 * Opens conversation `id` of machine `m` as a tab, or goes to its tab. Opened from the files
 * panel's drawer, that closes; either way the focus goes to the tab's content.
 */
export function openSession(m: MachineId, id: string): void {
  if (!router) return
  if (ui.rightDrawer) setRightDrawer(false)
  open(sessionTab(m, id))
}

/**
 * Conversation `toId` of machine `m` takes the place of `fromId`, which is about to be removed: in
 * its tab, or, when `toId` is open already (here or in another window), there, and the tab of
 * `fromId` closes. The address of `fromId` is replaced, so going back never leads to it. A `fromId`
 * whose tab is gone by the time another window answered leaves `toId` to open as `openSession`
 * would. Resolves once that is done, or once it is known that nothing is to be.
 *
 * `onlyInPlace`: the user did not ask for `toId` just now. When they are at another tab by then,
 * they stay there, and a `fromId` whose tab is gone opens nothing.
 */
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
  // One change for both: closing `fromId` first would show its neighbour in between.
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

/**
 * Opens file `path` of machine `m` as a tab, or goes to its tab, at `line` when given (else at
 * the line it was opened at). `from`: the part it was picked in; a new tab then opens in the part
 * used last beside that one, when there is another.
 */
export function openFile(m: MachineId, path: string, line?: number, from?: PartId): void {
  if (!router) return
  if (ui.rightDrawer) setRightDrawer(false)
  const tab: Tab = { kind: 'file', machine: m, path }
  open(line === undefined ? tab : { ...tab, line }, from)
}

let closeGuard: ((tab: Tab) => Promise<boolean>) | null = null
/** The closings the guard has not answered yet, by tab. */
const closing = new Map<string, Promise<boolean>>()

/**
 * `fn` says whether a tab the user closes may go; `null`: every one may. Not asked about the tabs
 * that go by themselves (a conversation deleted, a machine removed).
 */
export function setCloseGuard(fn: ((tab: Tab) => Promise<boolean>) | null): void {
  closeGuard = fn
  closing.clear()
}

/**
 * Takes the tabs out. When the current one is among them, the address goes to the one that takes
 * its place (`notice`: saying a conversation is gone).
 */
function drop(keys: string[], notice = false): void {
  const before = state.value
  const was = activeTab.value
  // The current ones last: what one gives way to must not be one going as well.
  const isCurrent = (key: string) => partWith(before.root, key)?.active === key
  const inOrder = [...keys.filter((k) => !isCurrent(k)), ...keys.filter(isCurrent)]
  const next = inOrder.reduce((l, key) => withoutTab(l, key, latest), before)
  if (next === before) return
  put(next)
  // The part without a current tab is the one that went.
  if (away.value && !undecided && next.current !== before.current) decided()
  const now = activeTab.value
  if ((was && tabKey(was)) !== (now && tabKey(now))) void follow('replace', { notice })
}

/**
 * Closes the tab, if the guard lets it; when it is the current one by then, its right, else its
 * left, takes its place. Whether it closed; without a guard it did before this returns.
 */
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

/** Takes the tab out as closing it would, without asking the guard; `null` when it is not open. */
export function takeTab(key: string): Tab | null {
  const tab = tabs.value.find((t) => tabKey(t) === key) ?? null
  if (tab) drop([key])
  return tab
}

/**
 * Opens `tab` at `to` (`null`, or a part that is gone: in the current part), or goes to its tab.
 * The tab the address is waiting for is there with that: the address stays as it is.
 */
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
  // The code learnt from the address, under the path as this tab spells it.
  const code = codeOfTab.get(tabKey(question!.tab))
  if (code !== undefined) codeOfTab.set(tabKey(tab), code)
  put(next)
  decided()
}

/** `l` with the tab moved, in a part `made` when a new one is made; `l` when nothing changes. */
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

/**
 * Moves the tab. Within its part the current tab stays; elsewhere it is the current one of the
 * part it goes to, and that part the current one.
 */
export function moveTab(key: string, to: Target): void {
  const l = state.value
  const next = withTabMoved(l, key, to, nextId())
  if (next === l) return
  if ('side' in to || partWith(l.root, key)!.id !== to.part) show(next)
  else put(next)
}

/**
 * Where the part a tab goes to is once it was moved there, in a main area of `size`; `null`: a tab
 * this window does not have.
 */
export function rectAfterMove(key: string | null, to: Target, size: Size): Rect | null {
  const l = state.value
  const made = nextId()
  let next = l
  if (key !== null) next = withTabMoved(l, key, to, made)
  else if ('side' in to) next = withPart(l, sessionTab('local', ''), to.part, to.side, made)
  const { parts: rects } = rectsOf(next.root, size)
  return rects.get(made) ?? rects.get(to.part) ?? null
}

/** Puts `next` in place of everything, as a `layout` kept from before. */
export function restoreLayout(next: Layout): void {
  show(next, { how: 'replace', picked: true })
}

/**
 * Moves the divider after item `index` of the split at `path` by `delta` px, in a main area of
 * size `box`.
 */
export function resizeSplit(path: number[], index: number, delta: number, box: Size): void {
  const next = withDividerMoved(state.value, path, index, delta, box)
  if (next !== state.value) put(next)
}

/** What a tab is called: its title, and what tells it apart (shown in grey) or `null`. */
export function tabLabel(tab: Tab): { title: string; detail: string | null } {
  if (tab.kind === 'session') {
    const s = sessionsOf(tab.machine).sessions?.find((x) => x.id === tab.id)
    return { title: s ? titleOf(s) : texts.loading, detail: null }
  }
  const title = baseName(tab.machine, tab.path)
  const detail: string[] = []
  const key = tabKey(tab)
  const twin = tabs.value.some(
    (t) => t.kind === 'file' && tabKey(t) !== key && baseName(t.machine, t.path) === title,
  )
  const parent = twin ? parentOf(tab.machine, tab.path) : null
  if (parent !== null) detail.push(baseName(tab.machine, parent))
  if (tab.machine !== 'local') detail.push(machineOf(tab.machine)?.name ?? tab.machine)
  return { title, detail: detail.length > 0 ? detail.join(' · ') : null }
}

/**
 * Conversation `id` of machine `m` is gone: its tab closes. When the address is that
 * conversation and has no tab, it goes back to the current tab of the current part, else to `/`;
 * `notice` says so where the address goes. Only once for one address.
 */
export function closeGoneSession(r: Router, m: MachineId, id: string, notice: boolean): void {
  // Told of an address before the watch here saw it (swBridge's is made first).
  if (r === router && r.currentRoute.value.fullPath !== lastRoute?.fullPath) sync(r)
  drop([tabKey(sessionTab(m, id))], notice)
  if (!away.value || !onSession(r.currentRoute.value, m, id)) return
  decided()
  void follow('replace', { notice })
}

const signedOut = () => session.phase === 'ready' && !session.signedIn
const ready = () => session.phase === 'ready' && session.signedIn && !lockState.locked

type Start = { window: string; layout?: Layout | null }
let start: Start = { window: '' }
/**
 * Before App is mounted: `window` is who writes what is kept, as a window opened from another
 * starts with a copy of that one's. `layout`: what the window starts from, going to its current tab
 * when the address is `/`; `null`: without tabs; left out: from what it kept itself. Not called, on
 * phones and tablets: from what it kept itself, else from the tabs of the window changed last.
 */
export function setTabsStart(s: Start): void {
  start = s
}

/**
 * This window is `window` from now on. Without `keep` its tabs go, all but the address's; nobody is
 * asked, as they are another window's, open there with whatever is unsaved.
 */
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
    // So the address is looked at again, as that of a page just loaded.
    lastRoute = null
    if (router !== null) sync(router)
  }
  if (router !== null && !signedOut()) write()
}

/** What is kept without a version: tabs in one part. What is no tab is left out. */
function asOnePart(saved: Record<string, unknown>): Layout {
  const kept: Tab[] = []
  for (const x of Array.isArray(saved.tabs) ? saved.tabs : []) {
    const t = asTab(x)
    if (t && !kept.some((k) => tabKey(k) === tabKey(t))) kept.push(t)
  }
  const active = kept.map(tabKey).find((key) => key === saved.active) ?? null
  return changeParts(oneEmptyPart(newId()), (p) => ({ ...p, tabs: kept, active }))
}

/** What `storage` keeps under `key`; `null` when nothing, or nothing of ours that can be read. */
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

/**
 * The tabs of the window changed last, which are forgotten with that: a computer has them only from
 * a Hub that kept no groups of windows.
 */
export function takeTabsLast(): Layout | null {
  const last = readSaved(() => localStorage, TABS_LAST_KEY)
  try {
    localStorage.removeItem(TABS_LAST_KEY)
  } catch {
    // As it could not be read, either.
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
    // Storage unavailable (private mode, quota): the tabs last until the page closes.
  }
}

function forget(): void {
  try {
    sessionStorage.removeItem(TABS_KEY)
    localStorage.removeItem(TABS_LAST_KEY)
  } catch {
    // Nothing kept that could be forgotten.
  }
}

/**
 * A new window that starts on `/`: once signed in and unlocked, it goes to the tab current in the
 * window it started from, unless the address has moved on meanwhile.
 */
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

/** Whether a tab is known to be there, gone, or not known yet; for the watch to compare. */
function presence(t: Tab): string {
  if (gone(t)) return 'gone'
  return t.kind === 'session' && sessionsOf(t.machine).sessions === null ? 'unknown' : 'there'
}

/**
 * `to` is `from` with some of its query taken away: whoever did that did not go anywhere. Not the
 * line: that is another place in the file, as going back from it.
 */
function isStripped(from: RouteLocationNormalizedLoaded, to: RouteLocationNormalizedLoaded): boolean {
  const left = Object.keys(to.query)
  return (
    from.path === to.path &&
    from.query.line === to.query.line &&
    left.length < Object.keys(from.query).length &&
    left.every((k) => to.query[k] === from.query[k])
  )
}

/** Notes a new address; one that somebody else went to is to say what the current tab is. */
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

/** Brings the tabs in step with the address, the lists and the machines. */
function sync(r: Router): void {
  const route = r.currentRoute.value
  look(route)
  if (signedOut()) return
  const fromNotice = route.query.from === 'notification'
  const m = selectedMachine(route)
  const id = selectedSessionId(route)
  const here = id === null ? null : sessionTab(m, id)
  const isHere = (t: Tab) => here !== null && tabKey(t) === tabKey(here)
  const back = lockState.returnedFromLock
  // A notification's conversation is swBridge's to settle: it reads the list again first.
  const goneTabs = tabs.value.filter((t) => gone(t) && !(fromNotice && isHere(t)))
  const hereGone = goneTabs.some(isHere)
  drop(goneTabs.map(tabKey), back && hereGone)
  if (hereGone) closeGoneSession(r, m, id!, back)
  if (back && (sessionsOf(m).sessions !== null || machineGone(m))) {
    if (here !== null && !fromNotice && gone(here)) closeGoneSession(r, m, id!, true)
    lockState.returnedFromLock = false
  }
  if (undecided) settle(r, route)
}

/**
 * Makes the address's tab the current one, opening it when it is not open. An address without one
 * is left at that; a conversation not on the list may still come (it was just started).
 */
function settle(r: Router, route: RouteLocationNormalizedLoaded): void {
  if (typeof route.params.code === 'string') {
    const file = fileAt(r, route, route.params.code)
    if (file) reach(r, file)
    return
  }
  const id = selectedSessionId(route)
  if (id === null) {
    undecided = false
    return
  }
  const tab = sessionTab(selectedMachine(route), id)
  if (!gone(tab)) {
    reach(r, tab)
    return
  }
  question = null
  waiting.value = false
}

/** The address is `tab`'s: goes to its tab, once it may open here when it is not open. */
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
  // Locked, the window that has it is locked as well and would not give it away.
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
      // Locked meanwhile, it is asked again on unlocking.
      arriveAt(tab)
    }
  })
}

/** The address is `tab`'s: its tab is the current one from now on. */
function arriveAt(tab: Tab): void {
  const l = state.value
  const found = openTabOf(tab)
  const part = partOf(l, l.current)!
  put(found ? withFound(l, found, tab) : withTab(l, tab, part.id, besideBefore(part)))
  decided()
}

/**
 * Goes one further the same way, everything staying as it was before this address. With nothing
 * further that way, the address goes back to the current tab's.
 */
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

/** The line a file's address asks for: a whole number from 1; `undefined` otherwise. */
function lineOf(route: RouteLocationNormalizedLoaded): number | undefined {
  const q = route.query.line
  return typeof q === 'string' && /^[1-9]\d*$/.test(q) ? Number(q) : undefined
}

/** What a file's address stands for; `null` until its code is known, which is asked for once. */
function fileAt(r: Router, route: RouteLocationNormalizedLoaded, code: string): FileOf | null {
  const m = typeof route.params.machine === 'string' ? route.params.machine : 'local'
  if (machineGone(m)) return null
  const known = fileOfCode.get(code)
  if (known === undefined) {
    if (resolving !== code && ready()) resolve(r, code)
    return null
  }
  // A code of another machine's file, put on this machine's address.
  if (known.machine !== m) {
    linkGone()
    return null
  }
  const line = lineOf(route)
  const tab: FileOf = { kind: 'file', machine: m, path: known.path }
  codeOfTab.set(tabKey(fileTabOf(m, known.path) ?? tab), code)
  return line === undefined ? tab : { ...tab, line }
}

function linkGone(): void {
  undecided = false
  fileLinkState.state = 'gone'
}

/** Asks the core what `code` is; an answer for an address left meanwhile is dropped. */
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
      // Can't reach the core: asked again once it answers (the watch follows `ready`).
      if (!(e instanceof Unreachable)) linkGone()
    },
  )
}

/**
 * Goes up when a file moved onto the path of another one with a tab: that tab shows another file
 * by now, though nothing else about it tells.
 */
export const replacedTabs = ref(0)

type Moved = (m: MachineId, from: string, to: string) => void
const movedListeners = new Set<Moved>()
/** `fn` hears that `from` became `to` for the tabs, and for files without one. */
export function onFilesMoved(fn: Moved): () => void {
  movedListeners.add(fn)
  return () => movedListeners.delete(fn)
}
function filesMoved(m: MachineId, from: string, to: string): void {
  retargetEdits(m, from, to)
  for (const fn of [...movedListeners]) fn(m, from, to)
}

/**
 * Moves the tabs of `from` and of everything in it on machine `m` to where they are once `from`
 * became `to` (renamed or moved in the Hub), keeping what they show and where they were. The new
 * codes are asked for first; until all of them are had nothing changes, and when one cannot be
 * had (the core cannot be reached) nothing does: those tabs say the file is not there.
 */
export async function retargetFiles(m: MachineId, from: string, to: string): Promise<void> {
  // Also of files without a tab, and before anything is waited for: the new path may be opened
  // right away.
  retargetDrafts(m, from, to)
  const moving = tabs.value.flatMap((t) => {
    if (t.kind !== 'file' || t.machine !== m) return []
    const path = movedPath(m, t.path, from, to)
    return path === null ? [] : [{ tab: t, path }]
  })
  if (moving.length === 0) {
    // One may be on its way to another window (pack.ts).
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
    // As it is by now; closed meanwhile, it takes no other one's place.
    const tab = tabs.value.find((t) => tabKey(t) === key)
    if (tab?.kind !== 'file') return
    const next: FileOf = { ...tab, path }
    moved.set(key, next)
    const old = codeOfTab.get(key)
    codeOfTab.delete(key)
    if (old !== undefined) oldCodes.set(key, old)
    remember(codes[i]!, next)
  })
  // A file moved onto one that has a tab (deleted before): one tab is left, of the file moved.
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
    // Shown in its part, it gives way to the file moved onto it when that is there too.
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
  // The address still holds the current tab's old code until it is replaced: that code says the
  // new path meanwhile, so the address keeps its tab.
  for (const [key, old] of oldCodes) {
    if (key === activeWas) fileOfCode.set(old, { machine: m, path: moved.get(key)!.path })
    else fileOfCode.delete(old)
  }
  if (current === undefined) return
  await follow('replace')
  const old = oldCodes.get(activeWas!)
  if (old !== undefined) fileOfCode.delete(old)
}

/**
 * Follows the address, the lists and the machines with router `r`. App calls it in its setup,
 * so the watches end with App and every mounted App starts as a page just loaded.
 */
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
  // Only what this window kept says it is not new: what it writes from now on does not count.
  const own = start.layout === undefined ? readSaved(() => sessionStorage, TABS_KEY) : null
  const saved =
    start.layout === undefined
      ? (own ?? (start.window === '' ? readSaved(() => localStorage, TABS_LAST_KEY) : null))
      : start.layout
  put(saved ?? oneEmptyPart(newId()))
  // Before the address is followed: the tabs may go, and nothing is written, once signed out.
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
      const m = selectedMachine(route)
      const id = selectedSessionId(route)
      return [
        route.fullPath,
        signedOut(),
        ready(),
        lockState.returnedFromLock,
        machinesState.loaded,
        machinesState.order.join('\u0000'),
        sessionsOf(m).sessions === null,
        id === null ? '' : presence(sessionTab(m, id)),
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
      // Signing out empties the tabs: that must not be written back.
      if (!signedOut()) write()
    },
  )
  // Loaded again before anything changes, it starts from the same, not from another window's.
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
