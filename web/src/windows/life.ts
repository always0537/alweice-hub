// `closed` of a window stays false while its page loads again. A browser may refuse to close one.
import { computed, effectScope, type EffectScope, nextTick, onScopeDispose, ref, watch } from 'vue'
import { lockState } from '../lock'
import { session } from '../session'
import { fileLinkState, tabs, waitingElsewhere } from '../workspace/tabs'
import { becomeMain, detached, type Me, me, nameOf, settled } from './me'
import { isOpen } from './messages'
import { dropRecord, groupRecords, myWant, onRecords, readRecord, signedOut } from './records'

const LOOK_MS = 1000
const LOOKS_AFTER_MS = [300, 1000, 3000]
const ASK_MS = 5000
const SILENT_MAX = 3
const CLOSE_MS = 1000
const LOAD_MS = 3000

export const ready = (): boolean =>
  session.phase === 'ready' && session.signedIn && !lockState.locked

let closing = false
function closeSelf(): void {
  if (closing) return
  closing = true
  let left = false
  const leave = () => (left = true)
  window.addEventListener('pagehide', leave)
  window.close()
  // When the browser asks whether to leave the page, the user answers before this runs.
  setTimeout(() => {
    window.removeEventListener('pagehide', leave)
    if (left) return
    closing = false
    if (!signedOut()) becomeMain(true)
  }, CLOSE_MS)
}

const holds = ref(0)
export function holdClose(): () => void {
  let held = true
  holds.value++
  return () => {
    if (held) holds.value--
    held = false
  }
}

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

function mainOfOpener(name: string): Window | null {
  let main: Window | undefined
  try {
    main = (window.opener as Window | null)?.__hubMain
  } catch {
    // Reading a window that shows another site throws.
  }
  if (!main) return null
  try {
    if (!main.closed && main.name !== name) return null
  } catch {
  }
  return main
}

function mainByName(name: string): Window | null {
  try {
    const found = window.open('', name)
    if (found?.location.href !== 'about:blank') return found
    // Not found by its name, the browser opened a new blank one.
    found.close()
  } catch {
  }
  return null
}

const mainName = ({ group }: Me) => nameOf({ group, id: 'main' })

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
      // Reading it throws while a page is on its way, and when it shows another site.
      if (++refused >= 2) gone()
    }
  }

  let ended = false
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

export async function startLife(): Promise<void> {
  // Before anything is waited for: once the main window is closed there is no `opener`.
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
        await nextTick()
        if (empty.value) closeSelf()
      },
      { immediate: true },
    )
  })
}

export function stopLife(): void {
  scope?.stop()
  scope = null
}
