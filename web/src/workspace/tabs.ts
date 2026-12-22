// The main area's tabs (PRD-37): conversations and files, in the order the user keeps them. The
// address is the only "current tab": opening a tab is `router.push`, so going back and forward
// moves between the tabs visited, and the watch in `startTabs` makes the address's tab the current
// one, opening it next to the tab current before when it is not open yet (also when going back to
// a tab closed since).
//
// A conversation's tab closes when its machine's list no longer has it (deleted, or its agent
// removed); every tab of a machine closes when the machine is removed. When that is the current
// tab, the address moves to the tab on its right, else its left, else `/`, as closing it would
// (`closeGoneSession`): the one way the page leaves a conversation that is gone, also coming back
// from the lock and opening one from a notification (swBridge.ts), which say so (gone.ts).
//
// A file's address holds the core's code for its machine and path (`/files/<code>`,
// `/m/<machine>/files/<code>`), never the path itself, so the history has no file names: the
// path is asked for (`resolveFileLink`) when an address is opened, and a code is asked for
// (`encodeFileLink`) when a tab is gone to. The codes learnt are kept in memory until locking or
// signing out. A file's tab never closes because the file is gone; its tab says so (FileTab).
//
// Each browser window keeps its own tabs (sessionStorage, so loading the page again restores
// them); every change is also written to localStorage, where a new window starts from, going to
// the tab that was current there. Signing out forgets both.
import { computed, onScopeDispose, reactive, ref, watch, type Ref, type WatchStopHandle } from 'vue'
import type { RouteLocationNormalizedLoaded, Router } from 'vue-router'
import { Unreachable, type MachineId } from '../api'
import { setKeptConversations } from '../conversations'
import { encodeFileLink, resolveFileLink } from '../files/api'
import { retargetDrafts } from '../files/edit/drafts'
import { retargetEdits, saveBeforeRetarget } from '../files/edit/edits'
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
import { focusContent } from './layout'

export type Tab =
  | { kind: 'session'; machine: MachineId; id: string }
  /** `mode` only for a Markdown or html file being edited; without it the file is viewed. */
  | { kind: 'file'; machine: MachineId; path: string; line?: number; mode?: 'edit' }

export type FileMode = 'view' | 'edit'

/** This window's tabs and current tab (sessionStorage). */
export const TABS_KEY = 'alweice-hub-tabs'
/** The tabs of the window changed last, where a new window starts (localStorage). */
export const TABS_LAST_KEY = 'alweice-hub-tabs-last'

const list = ref<Tab[]>([])
/** Every open tab, in the order shown. */
export const tabs: Readonly<Ref<readonly Tab[]>> = list
const activeKey = ref<string | null>(null)
/** The tab of the address; `null` when the address has none (`/`, a conversation not listed). */
export const activeTab: Readonly<Ref<Tab | null>> = computed(
  () => list.value.find((t) => tabKey(t) === activeKey.value) ?? null,
)

// The router `startTabs` follows; `null` until App is set up.
let router: Router | null = null
// The current tab's key before the address last changed: a new tab opens on its right.
let previousActive: string | null = null
// The address the watch saw last.
let lastPath: string | null = null
// The address being replaced, after its tab was closed: its tab must not open again meanwhile.
let leaving: string | null = null

/** A file address being opened: its code being read, or a code that no longer works. */
export const fileLinkState = reactive({ state: 'none' as 'none' | 'resolving' | 'gone' })
// The codes learnt, both ways: by a file tab's key, and what each code is.
const codeOfTab = new Map<string, string>()
const fileOfCode = new Map<string, { machine: MachineId; path: string }>()
// The code whose path is being asked for, so it is asked once.
let resolving: string | null = null

function remember(code: string, tab: Tab & { kind: 'file' }): void {
  codeOfTab.set(tabKey(tab), code)
  fileOfCode.set(code, { machine: tab.machine, path: tab.path })
}

function forgetCodes(): void {
  codeOfTab.clear()
  fileOfCode.clear()
  resolving = null
}

/** What tells a tab from every other one. */
export function tabKey(tab: Tab): string {
  return tab.kind === 'session'
    ? `session\u0000${tab.machine}\u0000${tab.id}`
    : `file\u0000${tab.machine}\u0000${tab.path}`
}

const sessionTab = (m: MachineId, id: string): Tab => ({ kind: 'session', machine: m, id })

/** The address shows conversation `id` of machine `m`. */
function onSession(route: RouteLocationNormalizedLoaded, m: MachineId, id: string): boolean {
  return onConversation(route) && selectedMachine(route) === m && selectedSessionId(route) === id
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

/** A file's address: the code in place of its path, and the line to show when given. */
function fileAddress(m: MachineId, code: string, line?: number): string {
  const path = m === 'local' ? `/files/${code}` : `/m/${encodeURIComponent(m)}/files/${code}`
  return line === undefined ? path : `${path}?line=${line}`
}

/** The code of a file's tab: the one learnt, else the core's; `null` when it cannot be had. */
async function codeOf(t: Tab & { kind: 'file' }): Promise<string | null> {
  const known = codeOfTab.get(tabKey(t))
  if (known !== undefined) return known
  try {
    const code = await encodeFileLink(t.machine, t.path)
    remember(code, t)
    return code
  } catch {
    // Can't reach the core: the app says so already. A refusal: the tab cannot be gone to.
    return null
  }
}

/** The tab's address; `null` when it cannot be had. */
async function addressOf(t: Tab): Promise<string | null> {
  if (t.kind === 'session') return sessionPath(t.machine, t.id)
  const code = await codeOf(t)
  return code === null ? null : fileAddress(t.machine, code, t.line)
}

/** The open tab of file `path` of machine `m`, however its path is spelled there. */
function fileTabOf(m: MachineId, path: string): (Tab & { kind: 'file' }) | null {
  const key = pathKey(m, path)
  const found = list.value.find((t) => t.kind === 'file' && pathKey(t.machine, t.path) === key)
  return (found as (Tab & { kind: 'file' }) | undefined) ?? null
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
  const next: Tab = mode === 'edit' ? { ...rest, mode } : rest
  list.value = list.value.map((t) => (t === tab ? next : t))
}

/** Takes the tab out; where it was, `-1` when it was not open. */
function takeOut(key: string): number {
  const at = list.value.findIndex((t) => tabKey(t) === key)
  if (at >= 0) list.value = list.value.filter((_, i) => i !== at)
  return at
}

/** The tab that takes the place of the one that was at `at`: its right, else its left. */
const neighbourOf = (at: number): Tab | null => list.value[at] ?? list.value[at - 1] ?? null

/**
 * Leaves the address for `to`'s (`/` when none) without a new history entry, saying the
 * conversation is gone there when `notice`.
 */
async function leaveFor(r: Router, to: Tab | null, notice: boolean): Promise<void> {
  const from = r.currentRoute.value.fullPath
  leaving = from
  const target = (to && (await addressOf(to))) ?? '/'
  if (r.currentRoute.value.fullPath !== from) return
  if (notice) showGoneAt(target)
  await r.replace(target)
  // Not moved (the navigation failed): the address's tab may open again.
  if (r.currentRoute.value.fullPath === from && leaving === from) leaving = null
}

/**
 * Opened from the files panel's drawer, which then closes; either way the focus goes to the
 * tab's content once the address is there.
 */
async function goTo(r: Router, to: string): Promise<void> {
  if (r.currentRoute.value.fullPath !== to) await r.push(to)
  focusContent()
}

/** Opens conversation `id` of machine `m` as a tab, or goes to its tab. */
export function openSession(m: MachineId, id: string): void {
  if (!router) return
  if (ui.rightDrawer) setRightDrawer(false)
  if (activeKey.value === tabKey(sessionTab(m, id))) {
    focusContent()
    return
  }
  void goTo(router, sessionPath(m, id))
}

/**
 * Opens file `path` of machine `m` as a tab, or goes to its tab, at `line` when given (else at
 * the line it was opened at).
 */
export function openFile(m: MachineId, path: string, line?: number): void {
  if (!router) return
  const r = router
  if (ui.rightDrawer) setRightDrawer(false)
  const tab = fileTabOf(m, path) ?? { kind: 'file', machine: m, path }
  void (async () => {
    const code = await codeOf(tab)
    if (code === null) return
    await goTo(r, fileAddress(m, code, line ?? tab.line))
  })()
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
 * Closes the tab, if the guard lets it; when it is the current one by then, the address goes to
 * its right, else its left. Whether it closed; without a guard it did before this returns.
 */
export function closeTab(key: string): Promise<boolean> {
  const tab = list.value.find((t) => tabKey(t) === key)
  if (!tab) return Promise.resolve(false)
  if (closeGuard === null) return Promise.resolve(closeNow(key))
  const before = closing.get(key)
  if (before) return before
  const asked: Promise<boolean> = closeGuard(tab)
    .then((may) => may && closeNow(key))
    .finally(() => {
      if (closing.get(key) === asked) closing.delete(key)
    })
  closing.set(key, asked)
  return asked
}

function closeNow(key: string): boolean {
  const wasActive = key === activeKey.value
  const at = takeOut(key)
  if (at < 0) return false
  if (wasActive && router) void leaveFor(router, neighbourOf(at), false)
  return true
}

/** Moves the tab to `toIndex`; the current tab stays. */
export function moveTab(key: string, toIndex: number): void {
  const from = list.value.findIndex((t) => tabKey(t) === key)
  if (from < 0) return
  const next = list.value.filter((_, i) => i !== from)
  next.splice(Math.max(0, Math.min(toIndex, next.length)), 0, list.value[from]!)
  list.value = next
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
  const twin = list.value.some(
    (t) => t.kind === 'file' && tabKey(t) !== key && baseName(t.machine, t.path) === title,
  )
  const parent = twin ? parentOf(tab.machine, tab.path) : null
  if (parent !== null) detail.push(baseName(tab.machine, parent))
  if (tab.machine !== 'local') detail.push(machineOf(tab.machine)?.name ?? tab.machine)
  return { title, detail: detail.length > 0 ? detail.join(' · ') : null }
}

/**
 * Conversation `id` of machine `m` is gone: its tab closes. When the address is that
 * conversation, it goes where closing its tab would (its right, else its left), or, with no tab
 * of it, back to the tab current before, else to `/`; `notice` says so there. Only once for one
 * address.
 */
export function closeGoneSession(r: Router, m: MachineId, id: string, notice: boolean): void {
  const at = takeOut(tabKey(sessionTab(m, id)))
  const route = r.currentRoute.value
  if (!onSession(route, m, id) || leaving === route.fullPath) return
  let to: Tab | null
  if (at >= 0) to = neighbourOf(at)
  else to = list.value.find((t) => tabKey(t) === previousActive) ?? null
  void leaveFor(r, to, notice)
}

/** Opens `tab` (on the right of the tab current before) unless open, and makes it current. */
function makeCurrent(tab: Tab): void {
  const key = tabKey(tab)
  if (!list.value.some((t) => tabKey(t) === key)) {
    const after = list.value.findIndex((t) => tabKey(t) === previousActive)
    const next = [...list.value]
    next.splice(after >= 0 ? after + 1 : next.length, 0, tab)
    list.value = next
  }
  activeKey.value = key
}

const signedOut = () => session.phase === 'ready' && !session.signedIn
const ready = () => session.phase === 'ready' && session.signedIn && !lockState.locked

type Saved = { tabs: Tab[]; active: string | null }

const isText = (x: unknown): x is string => typeof x === 'string'

/** `x` as a tab; `null` when it is not one. */
function asTab(x: unknown): Tab | null {
  if (typeof x !== 'object' || x === null) return null
  const t = x as Record<string, unknown>
  if (!isText(t.machine)) return null
  if (t.kind === 'session' && isText(t.id)) return sessionTab(t.machine, t.id)
  if (t.kind !== 'file' || !isText(t.path)) return null
  const tab: Tab = { kind: 'file', machine: t.machine, path: t.path }
  if (t.mode === 'edit') tab.mode = 'edit'
  if (t.line === undefined) return tab
  if (!Number.isInteger(t.line) || (t.line as number) < 1) return null
  return { ...tab, line: t.line as number }
}

/** What `storage` keeps under `key`; `null` when nothing, or nothing that can be read. */
function readSaved(storage: () => Storage, key: string): Saved | null {
  let raw: string | null
  try {
    raw = storage().getItem(key)
  } catch {
    return null
  }
  if (raw === null) return null
  let saved: unknown
  try {
    saved = JSON.parse(raw)
  } catch {
    return null
  }
  if (typeof saved !== 'object' || saved === null) return null
  const { tabs: found, active } = saved as { tabs?: unknown; active?: unknown }
  const out: Tab[] = []
  for (const x of Array.isArray(found) ? found : []) {
    const t = asTab(x)
    if (t && !out.some((o) => tabKey(o) === tabKey(t))) out.push(t)
  }
  return { tabs: out, active: isText(active) ? active : null }
}

function write(saved: string): void {
  try {
    sessionStorage.setItem(TABS_KEY, saved)
    localStorage.setItem(TABS_LAST_KEY, saved)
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
function goToSaved(r: Router, active: string): void {
  let done = false
  let stop: WatchStopHandle | undefined
  const end = () => {
    done = true
    stop?.()
  }
  stop = watch(
    () => [ready(), r.currentRoute.value.path] as const,
    async ([ok, at]) => {
      if (done) return
      if (at !== '/') return end()
      if (!ok) return
      end()
      const tab = list.value.find((t) => tabKey(t) === active)
      const to = tab ? await addressOf(tab) : null
      if (to !== null && r.currentRoute.value.path === '/') await r.replace(to)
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

/** Brings the tabs in step with the address, the lists and the machines. */
function sync(r: Router): void {
  const route = r.currentRoute.value
  if (route.fullPath !== lastPath) {
    if (lastPath !== null) previousActive = activeKey.value
    lastPath = route.fullPath
    if (leaving !== route.fullPath) leaving = null
    fileLinkState.state = 'none'
    resolving = null
  }
  if (signedOut()) {
    activeKey.value = null
    return
  }
  const fromNotice = route.query.from === 'notification'
  const m = selectedMachine(route)
  const id = selectedSessionId(route)
  const here = id === null ? null : sessionTab(m, id)
  const back = lockState.returnedFromLock
  // A notification's conversation is swBridge's to settle: it reads the list again first.
  const settledElsewhere = (t: Tab) => here !== null && fromNotice && tabKey(t) === tabKey(here)
  // The current tab last: the tab it gives way to must not be one going in the same update.
  const isCurrent = (t: Tab) => tabKey(t) === activeKey.value
  const goneTabs = list.value.filter((t) => gone(t) && !settledElsewhere(t))
  for (const t of [...goneTabs.filter((t) => !isCurrent(t)), ...goneTabs.filter(isCurrent)]) {
    const notice = back && here !== null && tabKey(t) === tabKey(here)
    if (t.kind === 'session') closeGoneSession(r, t.machine, t.id, notice)
    else closeGoneFile(r, t)
  }
  if (back && (sessionsOf(m).sessions !== null || machineGone(m))) {
    if (here !== null && !fromNotice && gone(here)) closeGoneSession(r, m, id!, true)
    lockState.returnedFromLock = false
  }
  if (leaving === route.fullPath) {
    activeKey.value = null
    return
  }
  if (typeof route.params.code === 'string') {
    syncFile(r, route, route.params.code)
    return
  }
  if (here === null || gone(here)) {
    activeKey.value = null
    return
  }
  makeCurrent(here)
}

/** The line a file's address asks for: a whole number from 1; `undefined` otherwise. */
function lineOf(route: RouteLocationNormalizedLoaded): number | undefined {
  const q = route.query.line
  return typeof q === 'string' && /^[1-9]\d*$/.test(q) ? Number(q) : undefined
}

/** A file's address: its tab, once what its code is is known; asked for once otherwise. */
function syncFile(r: Router, route: RouteLocationNormalizedLoaded, code: string): void {
  const m = typeof route.params.machine === 'string' ? route.params.machine : 'local'
  activeKey.value = null
  if (machineGone(m)) return
  const known = fileOfCode.get(code)
  if (known === undefined) {
    if (resolving === code || !ready()) return
    resolve(r, route.fullPath, code)
    return
  }
  // A code of another machine's file, put on this machine's address.
  if (known.machine !== m) {
    fileLinkState.state = 'gone'
    return
  }
  fileLinkState.state = 'none'
  const line = lineOf(route)
  const open = fileTabOf(m, known.path)
  if (open === null) {
    const tab: Tab = { kind: 'file', machine: m, path: known.path }
    makeCurrent(line === undefined ? tab : { ...tab, line })
    return
  }
  codeOfTab.set(tabKey(open), code)
  if (line !== undefined && open.line !== line) {
    list.value = list.value.map((t) => (t === open ? { ...open, line } : t))
  }
  activeKey.value = tabKey(open)
}

/** Asks the core what `code` is; an answer for an address left meanwhile is dropped. */
function resolve(r: Router, at: string, code: string): void {
  resolving = code
  fileLinkState.state = 'resolving'
  resolveFileLink(code).then(
    (file) => {
      if (r.currentRoute.value.fullPath !== at || resolving !== code) return
      resolving = null
      fileOfCode.set(code, file)
      sync(r)
    },
    (e: unknown) => {
      if (r.currentRoute.value.fullPath !== at || resolving !== code) return
      resolving = null
      // Can't reach the core: asked again once it answers (the watch follows `ready`).
      if (e instanceof Unreachable) return
      fileLinkState.state = 'gone'
    },
  )
}

/**
 * Goes up when a file moved onto the path of another one with a tab: that tab shows another file
 * by now, though nothing else about it tells.
 */
export const replacedTabs = ref(0)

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
  const moving = list.value.flatMap((t) => {
    if (t.kind !== 'file' || t.machine !== m) return []
    const path = movedPath(m, t.path, from, to)
    return path === null ? [] : [{ tab: t, path }]
  })
  if (moving.length === 0) return
  let codes: string[]
  try {
    codes = await Promise.all(moving.map((x) => encodeFileLink(m, x.path)))
  } catch {
    return
  }
  await saveBeforeRetarget(m, from, to)
  retargetFileTabs(m, from, to)
  retargetEdits(m, from, to)
  const moved = new Map<string, Tab & { kind: 'file' }>()
  const oldCodes = new Map<string, string>()
  moving.forEach(({ tab: before, path }, i) => {
    const key = tabKey(before)
    // As it is by now; closed meanwhile, it takes no other one's place.
    const tab = list.value.find((t) => tabKey(t) === key)
    if (tab?.kind !== 'file') return
    const next: Tab & { kind: 'file' } = { ...tab, path }
    moved.set(key, next)
    const old = codeOfTab.get(key)
    codeOfTab.delete(key)
    if (old !== undefined) oldCodes.set(key, old)
    remember(codes[i]!, next)
  })
  // A file moved onto one that has a tab (deleted before): one tab is left, of the file moved.
  const taken = new Map([...moved.values()].map((t) => [pathKey(m, t.path), t]))
  const replacing = (t: Tab) =>
    t.kind === 'file' && t.machine === m && !moved.has(tabKey(t))
      ? taken.get(pathKey(m, t.path))
      : undefined
  const activeTabWas = activeTab.value
  const inPlace = activeTabWas === null ? undefined : replacing(activeTabWas)
  const kept = list.value.filter((t) => !replacing(t))
  if (kept.length < list.value.length) replacedTabs.value++
  list.value = kept.map((t) => moved.get(tabKey(t)) ?? t)
  if (previousActive !== null) {
    const was = moved.get(previousActive)
    if (was) previousActive = tabKey(was)
  }
  const activeWas = activeKey.value
  const current = inPlace ?? (activeWas === null ? undefined : moved.get(activeWas))
  // The address still holds the current tab's old code until it is replaced: that code says the
  // new path meanwhile, so the address keeps its tab.
  for (const [key, old] of oldCodes) {
    if (key === activeWas && current) fileOfCode.set(old, { machine: m, path: current.path })
    else fileOfCode.delete(old)
  }
  if (!current) return
  activeKey.value = tabKey(current)
  const code = codeOfTab.get(tabKey(current))!
  if (router) await router.replace(fileAddress(m, code, current.line))
  const old = oldCodes.get(activeWas!)
  if (old !== undefined) fileOfCode.delete(old)
}

/** A file's tab whose machine is gone: closed as a conversation's would be. */
function closeGoneFile(r: Router, t: Tab): void {
  const key = tabKey(t)
  const wasActive = key === activeKey.value
  const at = takeOut(key)
  if (!wasActive || leaving === r.currentRoute.value.fullPath) return
  void leaveFor(r, neighbourOf(at), false)
}

/**
 * Follows the address, the lists and the machines with router `r`. App calls it in its setup,
 * so the watches end with App and every mounted App starts as a page just loaded.
 */
export function startTabs(r: Router): void {
  router = r
  activeKey.value = null
  previousActive = null
  lastPath = null
  leaving = null
  forgetCodes()
  fileLinkState.state = 'none'
  watch(
    () => lockState.locked || !session.signedIn,
    (away) => {
      if (away) forgetCodes()
    },
    { immediate: true },
  )
  // Only what this window kept says it is not new: what it writes from now on does not count.
  const own = readSaved(() => sessionStorage, TABS_KEY)
  const saved = own ?? readSaved(() => localStorage, TABS_LAST_KEY)
  list.value = saved?.tabs ?? []
  // Before the address is followed: the tabs may go, and nothing is written, once signed out.
  watch(
    signedOut,
    (out) => {
      if (!out) return
      list.value = []
      activeKey.value = null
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
        ...list.value.map((t) => `${tabKey(t)}=${presence(t)}`),
      ].join('\u0001')
    },
    () => sync(r),
    { immediate: true },
  )
  watch(
    () => list.value.flatMap((t) => (t.kind === 'session' ? [{ machine: t.machine, id: t.id }] : [])),
    (kept) => setKeptConversations(kept),
    { immediate: true },
  )
  watch(
    () => JSON.stringify({ tabs: list.value, active: activeTab.value && tabKey(activeTab.value) }),
    (now) => {
      // Signing out empties the tabs: that must not be written back.
      if (!signedOut()) write(now)
    },
  )
  if (own === null && saved?.active && r.currentRoute.value.path === '/') {
    goToSaved(r, saved.active)
  }
  onScopeDispose(() => {
    if (router === r) router = null
  })
}
