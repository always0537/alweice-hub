// Moving a tab to another window of the group with all it shows and what is unsaved (PRD-42 I5,
// ADR-42-5). The window it goes to asks for it (`want`) once it can take it; the one that has it
// takes it out and sends it (`pack`), and forgets it only once it hears that it arrived (`got`).
// Without an answer it is put back, so the words are in one of the two at any moment.
//
// A new window finds what it is to ask for in its record, and does so again when its page is loaded
// again meanwhile. When nothing comes, it opens the tab as any other: whatever the browser keeps of
// unsaved words is found then.
import { computed, effectScope, type EffectScope, nextTick, onScopeDispose, watch } from 'vue'
import { draftsRead, draftsSettled } from '../files/edit/drafts'
import { editOf } from '../files/edit/edits'
import { hasWords, readPackedEdit } from '../files/edit/handoff'
import { pathKey } from '../files/path'
import { lockState } from '../lock'
import { session } from '../session'
import { texts } from '../texts'
import { showToast } from '../toast'
import { focusCurrentTab } from '../workspace/layout'
import { type Packed, packTab, type TabPack, unpackTab } from '../workspace/pack'
import { asTab, fieldsOf, oneEmptyPart } from '../workspace/parts'
import { insertTab, type Tab, tabKey, tabs, takeTab, type Target } from '../workspace/tabs'
import { randomId } from './ask'
import { holdClose } from './life'
import { detached, me, settled } from './me'
import { isOpen, type Message, onMessage, post } from './messages'
import { bringToFront, openWindow } from './open'
import { clearWant, groupRecords, myWant, sameKey, whereIs, type WindowRecord } from './records'

/** How long either window waits for the other one. */
const WAIT_MS = 5000

const isText = (x: unknown): x is string => typeof x === 'string'

// The window that has the tab

interface Giving {
  to: string
  key: string
  packed: Packed | null
  timer?: ReturnType<typeof setTimeout>
  /** This window may close, should it have no tabs. */
  free(): void
}
/** By `nonce`, as everything here: the number of one move. */
const giving = new Map<string, Giving>()

/** Put back for want of an answer: its key, and whether words were typed into it since. */
const putBack = new Map<string, { key: string; hasNewWords(): boolean }>()

function send(nonce: string, g: Giving & { packed: Packed }): void {
  clearTimeout(g.timer)
  g.timer = setTimeout(() => keep(nonce, g), WAIT_MS)
  post('pack', { to: g.to, nonce, pack: g.packed.pack })
}

function keep(nonce: string, { packed, free }: Giving & { packed: Packed }): void {
  giving.delete(nonce)
  packed.keep()
  free()
  const { tab } = packed.pack
  const textNow = () =>
    tab.kind === 'file' ? (editOf(tab.machine, tab.path)?.state?.doc ?? null) : null
  const before = textNow()
  putBack.set(nonce, {
    key: tabKey(tab),
    hasNewWords() {
      const now = textNow()
      if (tab.kind !== 'file' || now === null || (before !== null && now.eq(before))) return false
      const { status } = editOf(tab.machine, tab.path)!
      return status === 'saving' || status === 'not-saved'
    },
  })
}

async function onWant({ from, key, nonce }: Message): Promise<void> {
  if (!isText(from) || !isText(key) || !isText(nonce)) return
  // Nothing leaves a window that is locked.
  if (!session.signedIn || lockState.locked) return
  const before = giving.get(nonce)
  if (before) {
    // Asked again by a page that was loaded again, and does not have what was sent to it.
    if (before.packed) send(nonce, before as Giving & { packed: Packed })
    return
  }
  // On its way to another window. Told that there is no such tab, this one would open a second one.
  if ([...giving.values()].some((g) => g.key === key)) return
  putBack.delete(nonce)
  const g: Giving = { to: from, key, packed: null, free: holdClose() }
  giving.set(nonce, g)
  const button = document.activeElement?.closest<HTMLElement>('[data-key]')
  const hadFocus = button?.dataset.key === key
  const packed = await packTab(key)
  if (packed === null) {
    giving.delete(nonce)
    g.free()
    post('pack', { to: from, nonce, pack: null })
    return
  }
  const given = Object.assign(g, { packed })
  if (lockState.locked || !session.signedIn) return keep(nonce, given)
  send(nonce, given)
  if (hadFocus && document.activeElement === document.body) focusCurrentTab()
}

async function onGot({ nonce }: Message): Promise<void> {
  if (!isText(nonce)) return
  const g = giving.get(nonce)
  const late = putBack.get(nonce)
  if (g?.packed) {
    clearTimeout(g.timer)
    giving.delete(nonce)
    g.packed.forget()
    await draftsSettled()
    g.free()
  } else if (late) {
    putBack.delete(nonce)
    // They are nowhere else. Both windows have the tab, then.
    if (late.hasNewWords()) return
    const free = holdClose()
    takeTab(late.key)
    // The record of its words goes with the next tick; the page must not go before that.
    await nextTick()
    await draftsSettled()
    free()
  }
}

// The window it goes to

interface Asking {
  from: string
  key: string
  to: Target | null
  /** What a new window opens when it does not get it. */
  tab: Tab | null
  timer: ReturnType<typeof setTimeout>
  free(): void
  /** Whether it was put in here. */
  done(isHere: boolean): void
}
const asking = new Map<string, Asking>()
/** Who sent what arrived here. */
const arrived = new Map<string, string>()

type Asked = Pick<Asking, 'from' | 'key'> & Partial<Pick<Asking, 'to' | 'tab'>> & { nonce?: string }

/**
 * Asks window `from` for its tab `key`, which goes to `to` (`null`: in the current part). Whether
 * it came with all that is unsaved; `false` also when this was asked before and is not settled yet.
 */
export function askFor({
  from,
  key,
  to = null,
  tab = null,
  nonce = randomId(),
}: Asked): Promise<boolean> {
  if (me.value === null || asking.has(nonce)) return Promise.resolve(false)
  const { id } = me.value
  return new Promise((done) => {
    const timer = setTimeout(() => void missed(nonce), WAIT_MS)
    asking.set(nonce, { from, key, to, tab, timer, free: holdClose(), done })
    post('want', { to: from, from: id, key, nonce })
  })
}

/** The tab does not come: the window asked has no such tab, or said nothing. */
async function missed(nonce: string): Promise<void> {
  const a = asking.get(nonce)
  if (!a) return
  clearTimeout(a.timer)
  asking.delete(nonce)
  if (a.tab) {
    // It may have gone to a third window: one place in a group has it (decision 3).
    const at = whereIs(a.key)
    const elsewhere = at !== null && at !== a.from && (await isOpen(at))
    if (!elsewhere && session.signedIn) insertTab(a.tab, null)
    clearWant()
  }
  a.free()
  a.done(false)
}

/** Whether the tab is on its way to or from this window, which is not settled yet. */
export const isMoving = (key: string): boolean =>
  [...giving.values(), ...asking.values()].some((x) => sameKey(x.key) === sameKey(key))

const isOpenHere = (tab: Tab): boolean =>
  tab.kind === 'file' &&
  tabs.value.some(
    (t) => t.kind === 'file' && pathKey(t.machine, t.path) === pathKey(tab.machine, tab.path),
  )

async function onPack({ nonce, pack }: Message): Promise<void> {
  if (!isText(nonce)) return
  const sender = arrived.get(nonce)
  if (sender !== undefined) {
    post('got', { to: sender, nonce })
    return
  }
  const a = asking.get(nonce)
  if (!a) return
  if (pack === null) return missed(nonce)
  const { v, tab: sentTab, edit = null } = fieldsOf(pack) ?? {}
  const tab = asTab(sentTab)
  const words = readPackedEdit(edit)
  // Words that cannot be read here must not go there.
  if (v !== 1 || tab === null || (edit !== null && words === null)) return
  clearTimeout(a.timer)
  // Its words are then on their way to this window's own record before the other one hears `got`.
  await draftsRead()
  // The same one may have come twice meanwhile.
  if (!arrived.has(nonce)) {
    asking.delete(nonce)
    if (!session.signedIn) {
      a.free()
      a.done(false)
      return
    }
    if (words !== null && hasWords(words.draft) && isOpenHere(tab)) {
      // Both windows have the file, and this one keeps its own text. Without an answer the other
      // one puts its tab back, and no words are lost.
      if (a.tab) clearWant()
      a.free()
      a.done(false)
      return
    }
    unpackTab(pack as TabPack, a.to)
    arrived.set(nonce, a.from)
    if (a.tab) clearWant()
    a.free()
    a.done(true)
    focusCurrentTab()
  }
  post('got', { to: a.from, nonce })
}

/** The main window is to ask for a tab of a detached one: only the one that takes it can ask. */
function onTake({ from, key }: Message): void {
  if (!isText(from) || !isText(key) || !session.signedIn || lockState.locked) return
  void askFor({ from, key })
}

/** Moves the tab of this detached window to the main one. To be called in a click. */
export async function moveToMain(key: string): Promise<void> {
  if (me.value === null) return
  const { id } = me.value
  // Not found by its name, it may still be there: then only it does not come to the front.
  if (!(await bringToFront('main')) && !(await isOpen('main'))) return
  post('take', { to: 'main', from: id, key })
}

/**
 * Opens a new window that asks for the tab, which stays here until then. `false`: the browser
 * blocked it, which is said. To be called in a click, and nothing is waited for before the window opens.
 */
export function moveToNewWindow(key: string, bounds: WindowRecord['bounds'] = null): boolean {
  const mine = me.value
  const tab = tabs.value.find((t) => tabKey(t) === key)
  if (mine === null || tab === undefined) return true
  // Asked for twice: the first window may not have come to asking yet.
  const underWay = [...groupRecords().values()].some(
    ({ want, left, at }) =>
      want?.from === mine.id && want.key === key && !left && Date.now() - at < 2 * WAIT_MS,
  )
  if (underWay) return true
  const want = { from: mine.id, key, tab, nonce: randomId() }
  if (openWindow({ layout: oneEmptyPart('a1'), bounds, want })) return true
  showToast(texts.windowBlocked)
  return false
}

let hear!: () => void
/** Settles once this window hears what the others send it: only then can it ask for a tab. */
export const listening = new Promise<void>((resolve) => (hear = resolve))

let scope: EffectScope | null = null

/** Gives and takes tabs from now on; `startLife` was called before. */
export async function startMoves(): Promise<void> {
  await settled
  if (me.value === null || scope) return
  scope = effectScope(true)
  scope.run(() => {
    const stops = [
      onMessage('want', (m) => void onWant(m)),
      onMessage('pack', (m) => void onPack(m)),
      onMessage('got', (m) => void onGot(m)),
      onMessage('take', onTake),
    ]
    hear()
    onScopeDispose(() => {
      for (const stop of stops) stop()
    })
    const ready = computed(
      () => session.phase === 'ready' && session.signedIn && !lockState.locked,
    )
    watch(
      ready,
      async (is) => {
        if (!is || !detached.value) return
        await draftsRead()
        const want = myWant()
        if (want && ready.value) void askFor(want)
      },
      { immediate: true },
    )
  })
}

/** As a page that is closed (tests). */
export function stopMoves(): void {
  scope?.stop()
  scope = null
  for (const { timer } of [...giving.values(), ...asking.values()]) clearTimeout(timer)
  giving.clear()
  asking.clear()
  putBack.clear()
  arrived.clear()
}
