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
// Each browser window keeps its own tabs (sessionStorage, so loading the page again restores
// them); every change is also written to localStorage, where a new window starts from, going to
// the tab that was current there. Signing out forgets both.
import { computed, onScopeDispose, ref, watch, type Ref, type WatchStopHandle } from 'vue'
import type { RouteLocationNormalizedLoaded, Router } from 'vue-router'
import type { MachineId } from '../api'
import { setKeptConversations } from '../conversations'
import { showGoneAt } from '../gone'
import { lockState } from '../lock'
import { machinesState } from '../machines'
import { sessionPath } from '../paths'
import { onConversation, selectedMachine, selectedSessionId } from '../selected'
import { session } from '../session'
import { sessionsOf, titleOf } from '../sessions'
import { texts } from '../texts'

export type Tab =
  | { kind: 'session'; machine: MachineId; id: string }
  | { kind: 'file'; machine: MachineId; path: string; line?: number }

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

/** The tab's address; `null` when it cannot be had. */
async function addressOf(t: Tab): Promise<string | null> {
  if (t.kind === 'session') return sessionPath(t.machine, t.id)
  return null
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

/** Opens conversation `id` of machine `m` as a tab, or goes to its tab. */
export function openSession(m: MachineId, id: string): void {
  if (!router) return
  if (activeKey.value === tabKey(sessionTab(m, id))) return
  void router.push(sessionPath(m, id))
}

/** Closes the tab; when it is the current one, the address goes to its right, else its left. */
export function closeTab(key: string): void {
  const wasActive = key === activeKey.value
  const at = takeOut(key)
  if (at < 0 || !wasActive || !router) return
  void leaveFor(router, neighbourOf(at), false)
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
  return { title: tab.path, detail: null }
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
  if (t.line === undefined) return { kind: 'file', machine: t.machine, path: t.path }
  if (!Number.isInteger(t.line) || (t.line as number) < 1) return null
  return { kind: 'file', machine: t.machine, path: t.path, line: t.line as number }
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
  for (const t of [...list.value]) {
    if (!gone(t) || settledElsewhere(t)) continue
    const notice = back && here !== null && tabKey(t) === tabKey(here)
    if (t.kind === 'session') closeGoneSession(r, t.machine, t.id, notice)
    else closeGoneFile(r, t)
  }
  if (back && (sessionsOf(m).sessions !== null || machineGone(m))) {
    if (here !== null && !fromNotice && gone(here)) closeGoneSession(r, m, id!, true)
    lockState.returnedFromLock = false
  }
  if (leaving === route.fullPath || here === null || gone(here)) {
    activeKey.value = null
    return
  }
  makeCurrent(here)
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
