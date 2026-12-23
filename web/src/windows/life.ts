// When a window closes by itself (PRD-42 decisions 6 and 15, ADR-42-4): a detached one with its
// main window, without tabs, or signed out. Whether the main window is closed is read off a
// reference to it: `closed` stays false while it loads its page again, which nothing the page
// itself says tells from closing. A browser may refuse to close a window: then it goes on as a
// main window.
//
// The main window clears away the records of the detached ones the user closed.
import { computed, effectScope, type EffectScope, nextTick, onScopeDispose, ref, watch } from 'vue'
import { lockState } from '../lock'
import { session } from '../session'
import { fileLinkState, tabs, waitingElsewhere } from '../workspace/tabs'
import { becomeMain, detached, type Me, me, nameOf, settled } from './me'
import { isOpen } from './messages'
import { dropRecord, groupRecords, myWant, onRecords, readRecord, signedOut } from './records'

const LOOK_MS = 1000
/** Also looked at this long after the main window's page was left: it may have been closed. */
const LOOKS_AFTER_MS = [300, 1000, 3000]
/** How often the main window is asked, without a reference, and how often it may not answer. */
const ASK_MS = 5000
const SILENT_MAX = 3
/** How long a page may take to go once its window was closed. */
const CLOSE_MS = 1000
/** How long the page of a detached window may take to load again. */
const LOAD_MS = 3000

/** Signed in and not locked. */
export const ready = (): boolean =>
  session.phase === 'ready' && session.signedIn && !lockState.locked

let closing = false
/**
 * Closes this window; when that cannot be, it goes on as a main window with its tabs, or signed
 * out, as it is: at /login, keeping nothing.
 */
function closeSelf(): void {
  if (closing) return
  closing = true
  let left = false
  const leave = () => (left = true)
  window.addEventListener('pagehide', leave)
  window.close()
  // Asked whether to leave the page, the user answers before this runs.
  setTimeout(() => {
    window.removeEventListener('pagehide', leave)
    if (left) return
    closing = false
    if (!signedOut()) becomeMain(true)
  }, CLOSE_MS)
}

const holds = ref(0)
/** A tab is on its way here: without tabs, this window stays until the function returned is called. */
export function holdClose(): () => void {
  let held = true
  holds.value++
  return () => {
    if (held) holds.value--
    held = false
  }
}

/** Without tabs, and none is to come: a file's address has its tab only once its code is read. */
const empty = computed(
  () =>
    detached.value &&
    ready() &&
    tabs.value.length === 0 &&
    holds.value === 0 &&
    myWant() === null &&
    fileLinkState.state !== 'resolving' &&
    !waitingElsewhere.value,
)

/** The main window, by way of the one this was opened from. */
function mainOfOpener(name: string): Window | null {
  let main: Window | undefined
  try {
    main = (window.opener as Window | null)?.__hubMain
  } catch {
    // That one shows another site by now.
  }
  if (!main) return null
  try {
    // That one may have become a main window itself.
    if (!main.closed && main.name !== name) return null
  } catch {
    // The main window shows another site: `look` settles what that means.
  }
  return main
}

/** The main window by its name, which the browser finds without a click when it is open. */
function mainByName(name: string): Window | null {
  try {
    const found = window.open('', name)
    if (found?.location.href !== 'about:blank') return found
    // Not found: this is a new one.
    found.close()
  } catch {
    // It shows another site.
  }
  return null
}

const mainName = ({ group }: Me) => nameOf({ group, id: 'main' })

/** Closes this detached window once its main window (`main`, where it is known) is closed. */
function followMain(mine: Me, main: Window | null): void {
  const keep = (found: Window | null) => {
    main = found
    if (found) window.__hubMain = found
  }
  keep(main)

  let refused = 0
  const gone = () => {
    if (!signedOut()) closeSelf()
  }
  const look = () => {
    if (main === null) return
    if (main.closed) return gone()
    try {
      void main.location.href
      refused = 0
    } catch {
      // Once may be a page on its way; twice, the main window shows another site.
      if (++refused >= 2) gone()
    }
  }

  let ended = false
  // The first question does not count: the main window may just be loading, too.
  let silent = -1
  // Only once: each time the name is not found, a blank window flashes up.
  let named = false
  const ask = async () => {
    if (main !== null) return
    const answered = await isOpen('main')
    if (ended) return
    if (!answered) {
      if (++silent >= SILENT_MAX) gone()
      return
    }
    silent = 0
    if (!named) keep(mainByName(mainName(mine)))
    named = true
  }

  let leftSeen = readRecord('main')?.left
  const timers = new Set<ReturnType<typeof setTimeout>>()
  const stopHearing = onRecords(() => {
    const left = readRecord('main')?.left
    if (left !== undefined && left !== leftSeen) {
      for (const ms of LOOKS_AFTER_MS) timers.add(setTimeout(look, ms))
    }
    leftSeen = left
  })
  const looking = setInterval(look, LOOK_MS)
  const asking = setInterval(() => void ask(), ASK_MS)
  void ask()
  onScopeDispose(() => {
    ended = true
    stopHearing()
    clearInterval(looking)
    clearInterval(asking)
    for (const t of timers) clearTimeout(t)
  })
}

/**
 * Drops the records of the detached windows closed from now on. Those left before stay: when the
 * whole group was closed they say what it had.
 */
function followDetached(): void {
  const lefts = () => [...groupRecords()].flatMap(([id, { left }]) => (left ? [[id, left] as const] : []))
  const seen = new Map(lefts())
  const timers = new Set<ReturnType<typeof setTimeout>>()
  const check = async (id: string, left: number) => {
    const isLeft = () => readRecord(id)?.left === left
    if (isLeft() && !(await isOpen(id)) && isLeft()) dropRecord(id)
  }
  const stopHearing = onRecords(() => {
    for (const [id, left] of lefts()) {
      if (id === 'main' || seen.get(id) === left) continue
      seen.set(id, left)
      timers.add(setTimeout(() => void check(id, left), LOAD_MS))
    }
  })
  onScopeDispose(() => {
    stopHearing()
    for (const t of timers) clearTimeout(t)
  })
}

let scope: EffectScope | null = null

/** Follows the windows of this one's group from now on; `startTabs` was called before. */
export async function startLife(): Promise<void> {
  // Before anything is waited for: without the main window there is no `opener` to ask.
  const main = me.value?.main === false ? mainOfOpener(mainName(me.value)) : null
  await settled
  if (me.value === null || scope) return
  scope = effectScope(true)
  scope.run(() => {
    watch(
      me,
      (now, _before, onCleanup) => {
        if (now === null) return
        const following = effectScope()
        following.run(() => (now.main ? followDetached() : followMain(now, main)))
        onCleanup(() => following.stop())
      },
      { immediate: true },
    )
    watch(
      signedOut,
      (out) => {
        if (out && detached.value) closeSelf()
      },
      { immediate: true },
    )
    watch(
      empty,
      async (is) => {
        if (!is) return
        // Just signed in or unlocked, the address is looked at in the same turn as this.
        await nextTick()
        if (empty.value) closeSelf()
      },
      { immediate: true },
    )
  })
}

/** As a page that is closed (tests). */
export function stopLife(): void {
  scope?.stop()
  scope = null
}
