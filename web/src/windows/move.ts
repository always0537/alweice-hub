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

const WAIT_MS = 5000

const isText = (x: unknown): x is string => typeof x === 'string'

interface Giving {
  to: string
  key: string
  packed: Packed | null
  timer?: ReturnType<typeof setTimeout>
  free(): void
}
const giving = new Map<string, Giving>()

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
  if (!session.signedIn || lockState.locked) return
  const before = giving.get(nonce)
  if (before) {
    if (before.packed) send(nonce, before as Giving & { packed: Packed })
    return
  }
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
    if (late.hasNewWords()) return
    const free = holdClose()
    takeTab(late.key)
    await nextTick()
    await draftsSettled()
    free()
  }
}

interface Asking {
  from: string
  key: string
  to: Target | null
  tab: Tab | null
  timer: ReturnType<typeof setTimeout>
  free(): void
  done(isHere: boolean): void
}
const asking = new Map<string, Asking>()
const arrived = new Map<string, string>()

type Asked = Pick<Asking, 'from' | 'key'> & Partial<Pick<Asking, 'to' | 'tab'>> & { nonce?: string }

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

async function missed(nonce: string): Promise<void> {
  const a = asking.get(nonce)
  if (!a) return
  clearTimeout(a.timer)
  asking.delete(nonce)
  if (a.tab) {
    const at = whereIs(a.key)
    const elsewhere = at !== null && at !== a.from && (await isOpen(at))
    if (!elsewhere && session.signedIn) insertTab(a.tab, null)
    clearWant()
  }
  a.free()
  a.done(false)
}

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
  if (v !== 1 || tab === null || (edit !== null && words === null)) return
  clearTimeout(a.timer)
  await draftsRead()
  if (!arrived.has(nonce)) {
    asking.delete(nonce)
    if (!session.signedIn) {
      a.free()
      a.done(false)
      return
    }
    if (words !== null && hasWords(words.draft) && isOpenHere(tab)) {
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

function onTake({ from, key }: Message): void {
  if (!isText(from) || !isText(key) || !session.signedIn || lockState.locked) return
  void askFor({ from, key })
}

export async function moveToMain(key: string): Promise<void> {
  if (me.value === null) return
  const { id } = me.value
  if (!(await bringToFront('main')) && !(await isOpen('main'))) return
  post('take', { to: 'main', from: id, key })
}

export function moveToNewWindow(key: string, bounds: WindowRecord['bounds'] = null): boolean {
  const mine = me.value
  const tab = tabs.value.find((t) => tabKey(t) === key)
  if (mine === null || tab === undefined) return true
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
export const listening = new Promise<void>((resolve) => (hear = resolve))

let scope: EffectScope | null = null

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

export function stopMoves(): void {
  scope?.stop()
  scope = null
  for (const { timer } of [...giving.values(), ...asking.values()]) clearTimeout(timer)
  giving.clear()
  asking.clear()
  putBack.clear()
  arrived.clear()
}
