// The parts of the main area (PRD-42): tabs opened, moved and closed in several of them, and the
// address that follows the current tab of the current part.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { effectScope } from 'vue'
import type { MachineView, Session } from '../src/api'
import FileTab from '../src/components/files/FileTab.vue'
import { lockNow } from '../src/lock'
import {
  removeSessions,
  resetSessions,
  shownSessions,
  startSeenReporter,
} from '../src/sessions'
import { resetSession, session as appSession } from '../src/session'
import {
  activeTab,
  closeTab,
  currentPart,
  insertTab,
  layout,
  moveTab,
  openFile,
  openSession,
  parts,
  replaceSessionTab,
  resizeSplit,
  restoreLayout,
  setCloseGuard,
  setElsewhere,
  setSkipInHistory,
  type Side,
  shownSession,
  showTab,
  TABS_KEY,
  TABS_LAST_KEY,
  type Tab,
  tabKey,
  tabs,
  takeTab,
  usePart,
} from '../src/workspace/tabs'
import { serve, serveEdit } from './file-tab-helpers'
import {
  answer,
  calls,
  lastSocket,
  later,
  open,
  router,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

afterEach(() => {
  setElsewhere(null)
  setSkipInHistory(null)
  vi.useRealTimers()
})

const box: MachineView = {
  id: 'a',
  name: 'box',
  target: 'wc@box',
  os: 'windows',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.8.0',
  remoteApi: 1,
}
const session = (id: string, machine = 'local'): Tab => ({ kind: 'session', machine, id })
const file = (path: string, machine = 'local', line?: number): Tab =>
  line === undefined ? { kind: 'file', machine, path } : { kind: 'file', machine, path, line }
const key = (id: string) => tabKey(session(id))
const nameOf = (t: Tab | null) => (t === null ? null : t.kind === 'session' ? t.id : t.path)
/** Each part as `tabs*`, the current tab of the part marked, the current part in brackets. */
const shown = () =>
  parts.value.map((p) => {
    const names = p.tabs.map((t) => (t === p.active ? `${nameOf(t)}*` : nameOf(t))).join(' ')
    return p.id === currentPart.value ? `[${names}]` : names
  })
const active = () => nameOf(activeTab.value)
const address = () => router.currentRoute.value.fullPath
const partOf = (id: string) => parts.value.find((p) => p.tabs.some((t) => nameOf(t) === id))!.id
const LINK = 'POST /api/files/link'
const links = () => calls.filter((c) => `${c.method} ${c.path}` === LINK)
const code = (c: string) => ({ status: 200, body: { code: c } })
const has = (name: string) => wrapper.find(`[data-test=${name}]`).exists()

function signedInWith(sessions: Session[]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  for (const s of sessions) answer(`GET /api/sessions/${s.id}/items`, 'pending')
  answer('GET /api/machines', { status: 200, body: { machines: [box], configHosts: [] } })
  answer('GET /api/machines/a/api/sessions', { status: 200, body: { sessions: [], seq: 0, run: 'A' } })
  answer('GET /api/machines/a/api/agents', { status: 200, body: { agents: [] } })
}

const ALL = ['S1', 'S2', 'S3', 'S4', 'S5']

/** Signed in with S1 to S5 on the list, `ids` opened in that order in the only part. */
async function opened(...ids: string[]) {
  signedInWith(ALL.map((id) => sessionOf(id)))
  await open('/')
  for (const id of ids) {
    openSession('local', id)
    await settle()
  }
}

async function split(id: string, side: Side = 'right', part = currentPart.value) {
  moveTab(key(id), { part, side })
  await settle()
}

/** `S1 S2*` on the left, `[S3*]` on the right. */
async function two() {
  await opened('S1', 'S2', 'S3')
  await split('S3')
  expect(shown()).toEqual(['S1 S2*', '[S3*]'])
}

/** `S1*`, `S2*` and `S3*` in a part each, used in that order. */
async function three() {
  await opened('S1', 'S2', 'S3')
  await split('S2')
  await split('S3', 'bottom')
  for (const id of ['S1', 'S2', 'S3']) usePart(partOf(id))
  await settle()
  expect(shown()).toEqual(['S1*', 'S2*', '[S3*]'])
}

function spies() {
  return { push: vi.spyOn(router, 'push'), replace: vi.spyOn(router, 'replace') }
}

async function go(to: string) {
  await router.push(to)
  await settle()
}

describe('moving a tab', () => {
  it('to a side: a new part with it, the one before showing its neighbour (V11)', async () => {
    await opened('S1', 'S2', 'S3')
    showTab(key('S2'))
    await settle()
    const { push, replace } = spies()
    const before = currentPart.value
    moveTab(key('S2'), { part: before, side: 'right' })
    expect(shown()).toEqual(['S1 S3*', '[S2*]'])
    await settle()
    expect(address()).toBe('/sessions/S2')
    expect(push).not.toHaveBeenCalled()
    expect(replace).not.toHaveBeenCalled()

    // The last one of a part gives way to its left; one not shown comes with a new address.
    moveTab(key('S1'), { part: partOf('S2'), side: 'top' })
    await settle()
    expect(shown()).toEqual(['S3*', 'S2*', '[S1*]'])
    expect(address()).toBe('/sessions/S1')
    expect(push).not.toHaveBeenCalled()
    expect(replace).toHaveBeenCalledOnce()
  })

  it('to another part: at its place, or beside the current one there; an empty part goes (V12)', async () => {
    await two()
    moveTab(key('S1'), { part: partOf('S3'), index: 0 })
    await settle()
    expect(shown()).toEqual(['S2*', '[S1* S3]'])
    moveTab(key('S2'), { part: partOf('S3') })
    await settle()
    expect(shown()).toEqual(['[S1 S2* S3]'])
    expect(layout.value.root.kind).toBe('part')
    expect(address()).toBe('/sessions/S2')
  })

  it('does nothing where there is nothing to do (V13)', async () => {
    await two()
    const before = layout.value
    moveTab(key('S3'), { part: partOf('S3'), side: 'left' })
    moveTab(key('S9'), { part: partOf('S3'), side: 'left' })
    moveTab(key('S9'), { part: partOf('S3') })
    moveTab(key('S1'), { part: 'a999', side: 'left' })
    moveTab(key('S1'), { part: 'a999', index: 0 })
    expect(layout.value).toBe(before)
  })
})

describe('a part going (V14)', () => {
  it('the part used last before it is the current one, not the first', async () => {
    await three()
    usePart(partOf('S2'))
    usePart(partOf('S1'))
    usePart(partOf('S3'))
    usePart(partOf('S2'))
    await settle()
    const { replace } = spies()
    await closeTab(key('S2'))
    expect(shown()).toEqual(['S1*', '[S3*]'])
    await settle()
    expect(address()).toBe('/sessions/S3')
    expect(replace).toHaveBeenCalledOnce()
    // Another part going leaves the current one.
    takeTab(key('S1'))
    expect(shown()).toEqual(['[S3*]'])
  })

  it('the only one stays, empty, on /', async () => {
    await two()
    for (const id of ['S3', 'S1', 'S2']) {
      void closeTab(key(id))
      await settle()
    }
    expect(shown()).toEqual(['[]'])
    expect(address()).toBe('/')
    expect(has('empty')).toBe(true)
  })

  it('every conversation of the current part gone at once: one new address', async () => {
    await two()
    usePart(partOf('S1'))
    await settle()
    const { replace } = spies()
    removeSessions(['S1', 'S2'])
    await settle()
    expect(shown()).toEqual(['[S3*]'])
    expect(address()).toBe('/sessions/S3')
    expect(replace).toHaveBeenCalledOnce()
  })
})

describe('opening', () => {
  it('goes to the tab where it is, however a path is spelled (V15)', async () => {
    answer(LINK, code('c1'))
    await two()
    openSession('local', 'S1')
    expect(shown()).toEqual(['[S1* S2]', 'S3*'])
    openFile('a', 'C:\\W\\A.md')
    await settle()
    usePart(partOf('S3'))
    openFile('a', 'c:/w/a.md', 4)
    await settle()
    expect(shown()).toEqual(['[S1 C:\\W\\A.md* S2]', 'S3*'])
    expect(activeTab.value).toEqual(file('C:\\W\\A.md', 'a', 4))
    expect(address()).toBe('/m/a/files/c1?line=4')
  })

  it('a new one beside the current tab of the current part (V29)', async () => {
    await two()
    showTab(key('S1'))
    openSession('local', 'S4')
    expect(shown()).toEqual(['[S1 S4* S2]', 'S3*'])
    answer(LINK, code('c1'))
    openFile('local', '/w/a.md')
    expect(shown()).toEqual(['[S1 S4 /w/a.md* S2]', 'S3*'])
    await settle()
    expect(address()).toBe('/files/c1')
  })

  it('a file picked in a conversation, in another part when there is one (V16)', async () => {
    answer(LINK, code('c1'), code('c2'), code('c3'), code('c4'))
    await opened('S1', 'S2', 'S3')
    openFile('local', '/w/1.md', undefined, currentPart.value)
    await settle()
    expect(shown()).toEqual(['[S1 S2 S3 /w/1.md*]'])

    takeTab(tabKey(file('/w/1.md')))
    await split('S3')
    openFile('local', '/w/2.md', undefined, partOf('S3'))
    await settle()
    expect(shown()).toEqual(['[S1 S2 /w/2.md*]', 'S3*'])

    // Three parts: the one used last but for its own.
    await split('S1', 'top')
    usePart(partOf('S3'))
    usePart(partOf('S2'))
    usePart(partOf('S1'))
    openFile('local', '/w/3.md', 7, partOf('S1'))
    expect(partOf('/w/3.md')).toBe(partOf('S2'))
    // Open already in the part it is picked in: there.
    usePart(partOf('S3'))
    openFile('local', '/w/3.md', undefined, partOf('S2'))
    expect(currentPart.value).toBe(partOf('S2'))
    expect(activeTab.value).toEqual(file('/w/3.md', 'local', 7))
    await settle()
  })

  it('puts in and takes out (V17)', async () => {
    await two()
    const asked = vi.fn(async () => false)
    setCloseGuard(asked)
    expect(takeTab(key('S3'))).toEqual(session('S3'))
    expect(asked).not.toHaveBeenCalled()
    expect(takeTab(key('S3'))).toBeNull()
    expect(shown()).toEqual(['[S1 S2*]'])

    insertTab(session('S3'), null)
    expect(shown()).toEqual(['[S1 S2 S3*]'])
    insertTab(session('S1'), null)
    expect(shown()).toEqual(['[S1* S2 S3]'])
    insertTab(session('S4'), { part: currentPart.value, side: 'left' })
    expect(shown()).toEqual(['S1* S2 S3', '[S4*]'])
    insertTab(session('S5'), { part: partOf('S1'), index: 0 })
    expect(shown()).toEqual(['[S5* S1 S2 S3]', 'S4*'])
    await settle()
    expect(address()).toBe('/sessions/S5')

    // Without App: the same, and no address to change.
    wrapper.unmount()
    const push = vi.spyOn(router, 'push')
    insertTab(file('/w/a.md'), null)
    expect(active()).toBe('/w/a.md')
    expect(takeTab(tabKey(file('/w/a.md')))).toEqual(file('/w/a.md'))
    expect(active()).toBe('S1')
    expect(push).not.toHaveBeenCalled()
  })
})

describe('the divider (V9)', () => {
  it('moves by px, down to the smallest', async () => {
    await two()
    const size = { width: 1000, height: 600 }
    const sizes = () => (layout.value.root.kind === 'split' ? layout.value.root.sizes : [])
    resizeSplit([], 0, 100, size)
    expect(sizes()).toEqual([0.6, 0.4])
    resizeSplit([], 0, 900, size)
    expect(sizes()).toEqual([0.68, 0.32])
    const before = layout.value
    resizeSplit([], 0, 10, size)
    expect(layout.value).toBe(before)
  })
})

describe('putting a layout back (V30)', () => {
  it('everything is where it was, and new parts take ids never used', async () => {
    await two()
    const before = layout.value
    const wasShown = shown()
    takeTab(key('S3'))
    await settle()
    expect(address()).toBe('/sessions/S2')
    const { push, replace } = spies()
    restoreLayout(before)
    expect(layout.value).toBe(before)
    expect(shown()).toEqual(wasShown)
    await settle()
    expect(address()).toBe('/sessions/S3')
    expect(replace).toHaveBeenCalledOnce()
    expect(push).not.toHaveBeenCalled()

    const ids = parts.value.map((p) => p.id)
    await split('S1', 'bottom', partOf('S2'))
    expect(ids).not.toContain(partOf('S1'))
    restoreLayout({
      root: { kind: 'part', id: 'a500', tabs: [session('S1'), session('S2')], active: key('S1') },
      current: 'a500',
    })
    await split('S2')
    expect(partOf('S2')).toBe('a501')
  })
})

describe('the sidebar and a new conversation (V25)', () => {
  const card = (id: string) => wrapper.get(`[data-test=session][href="/sessions/${id}"]`)

  /** Clicks with `init`: whether the browser was left to follow the link itself. */
  function click(id: string, init: MouseEventInit): boolean {
    let left = false
    const seen = (e: Event) => {
      left = !e.defaultPrevented
      // jsdom cannot follow a link.
      e.preventDefault()
    }
    window.addEventListener('click', seen, { once: true })
    card(id).element.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, ...init }))
    return left
  }

  it('a plain click opens it here, going to where it is; any other is the browser\'s', async () => {
    await two()
    const { push, replace } = spies()
    expect(click('S1', { button: 0 })).toBe(false)
    expect(shown()).toEqual(['[S1* S2]', 'S3*'])
    await settle()
    expect(push).toHaveBeenCalledOnce()
    expect(replace).not.toHaveBeenCalled()

    const before = layout.value
    for (const init of [
      { ctrlKey: true },
      { shiftKey: true },
      { altKey: true },
      { metaKey: true },
      { button: 1 },
    ]) {
      expect(click('S4', init)).toBe(true)
    }
    await settle()
    expect(layout.value).toBe(before)
    expect(push).toHaveBeenCalledOnce()
  })

  it('the focus goes to the content, or stays in the input a draft brings it to', async () => {
    await opened('S1')
    await card('S2').trigger('click')
    await settle()
    expect(document.activeElement?.hasAttribute('data-part-content')).toBe(true)
    // As a view that takes the focus while it is drawn.
    const input = document.createElement('input')
    document.activeElement!.append(input)
    openSession('local', 'S1')
    input.focus()
    await settle()
    expect(document.activeElement).toBe(input)
    input.remove()
  })
})

describe('the address', () => {
  it('push for a tab, replace for a part and for a tab closed (V18)', async () => {
    await two()
    const { push, replace } = spies()
    const counts = () => [push.mock.calls.length, replace.mock.calls.length]
    usePart(partOf('S1'))
    await settle()
    expect(address()).toBe('/sessions/S2')
    expect(counts()).toEqual([0, 1])
    showTab(key('S3'))
    await settle()
    expect(address()).toBe('/sessions/S3')
    expect(counts()).toEqual([0, 2])
    openSession('local', 'S4')
    await settle()
    expect(counts()).toEqual([1, 2])
    showTab(key('S3'))
    await settle()
    expect(counts()).toEqual([2, 2])
    // Another part, and another tab of it.
    showTab(key('S1'))
    await settle()
    expect(address()).toBe('/sessions/S1')
    expect(counts()).toEqual([3, 2])
    void closeTab(key('S1'))
    await settle()
    expect(address()).toBe('/sessions/S2')
    expect(counts()).toEqual([3, 3])
    // The current one again: nothing.
    showTab(key('S2'))
    usePart(currentPart.value)
    await settle()
    expect(counts()).toEqual([3, 3])
  })

  it('does not take a tab back while the code of another is on its way (V19)', async () => {
    await two()
    lastSocket().serverOpen()
    lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
    const reply = later()
    answer(LINK, reply.reply)
    openFile('local', '/w/a.md')
    await settle()
    expect(shown()).toEqual(['S1 S2*', '[S3 /w/a.md*]'])
    expect(address()).toBe('/sessions/S3')
    // The list, the machines, another tab.
    removeSessions(['S5'])
    await settle()
    lastSocket().serverSend({
      machine: 'local',
      seq: 1,
      type: 'machine.removed',
      session: null,
      data: { id: 'a' },
    })
    await settle()
    void closeTab(key('S1'))
    await settle()
    expect(shown()).toEqual(['S2*', '[S3 /w/a.md*]'])
    expect(address()).toBe('/sessions/S3')
    reply.give(code('c1'))
    await settle()
    expect(shown()).toEqual(['S2*', '[S3 /w/a.md*]'])
    expect(address()).toBe('/files/c1')
  })

  it('stays when a code cannot be had, and is tried again (V20)', async () => {
    answer(LINK, 'network-error', code('c1'))
    serve('/w/a.md', 'hello')
    serveEdit('/w/a.md', 'hello')
    await opened('S1')
    openFile('local', '/w/a.md')
    await settle()
    // The page says it cannot reach the Hub until it answers again.
    appSession.phase = 'ready'
    await settle()
    expect(shown()).toEqual(['[S1 /w/a.md*]'])
    expect(wrapper.findComponent(FileTab).props()).toMatchObject({ path: '/w/a.md' })
    expect(address()).toBe('/sessions/S1')
    openSession('local', 'S1')
    await settle()
    expect(shown()).toEqual(['[S1* /w/a.md]'])
    expect(has('conversation')).toBe(true)
    expect(wrapper.findComponent(FileTab).exists()).toBe(false)
    expect(links()).toHaveLength(1)
    openFile('local', '/w/a.md')
    await settle()
    expect(links()).toHaveLength(2)
    expect(address()).toBe('/files/c1')
  })

  it('behind a file shown, its conversation is not the one open', async () => {
    answer(LINK, { status: 500 })
    serve('/w/a.md', 'hello')
    serveEdit('/w/a.md', 'hello')
    await opened('S1')
    const scope = effectScope()
    scope.run(() => startSeenReporter())
    try {
      const highlighted = () => wrapper.find('[data-test=session][aria-current=page]').exists()
      expect(shownSessions.value).toEqual([{ machine: 'local', id: 'S1' }])
      expect(highlighted()).toBe(true)
      openFile('local', '/w/a.md')
      await settle()
      appSession.phase = 'ready'
      await settle()
      expect(address()).toBe('/sessions/S1')
      expect(shownSessions.value).toEqual([])
      expect(highlighted()).toBe(false)
      openSession('local', 'S1')
      await settle()
      expect(shownSessions.value).toEqual([{ machine: 'local', id: 'S1' }])
      expect(highlighted()).toBe(true)
    } finally {
      scope.stop()
    }
  })

  it('is not the one of a code no longer waited for (V21)', async () => {
    await opened('S1', 'S2')
    const reply = later()
    answer(LINK, reply.reply)
    openFile('local', '/w/a.md')
    await settle()
    openSession('local', 'S1')
    await settle()
    expect(address()).toBe('/sessions/S1')
    const { push, replace } = spies()
    reply.give(code('c1'))
    await settle()
    expect(address()).toBe('/sessions/S1')
    expect(shown()).toEqual(['[S1* S2 /w/a.md]'])
    expect(push).not.toHaveBeenCalled()
    expect(replace).not.toHaveBeenCalled()
  })

  it('two picked at once: the later one, once', async () => {
    await opened('S1', 'S2', 'S3')
    openSession('local', 'S1')
    openSession('local', 'S2')
    await settle()
    expect(shown()).toEqual(['[S1 S2* S3]'])
    expect(address()).toBe('/sessions/S2')
    // Back to where the address still is.
    openSession('local', 'S1')
    openSession('local', 'S2')
    await settle()
    expect(shown()).toEqual(['[S1 S2* S3]'])
    expect(address()).toBe('/sessions/S2')
  })

  it('changed by the user, its tab and its part are the current ones (V22)', async () => {
    await two()
    await go('/sessions/S1')
    expect(shown()).toEqual(['[S1* S2]', 'S3*'])
    router.back()
    await settle()
    expect(shown()).toEqual(['S1* S2', '[S3*]'])
    await go('/sessions/S4?from=notification')
    expect(shown()).toEqual(['S1* S2', '[S3 S4*]'])
    answer('POST /api/files/link/resolve', { status: 200, body: { machine: 'local', path: '/w/a.md' } })
    await go('/files/zz')
    expect(shown()).toEqual(['S1* S2', '[S3 S4 /w/a.md*]'])
  })

  it('back from a line of a file goes to that file, also from one without an address', async () => {
    answer(LINK, code('c1'), { status: 403, body: { error: { code: 'NO', message: 'no' } } })
    await opened('S1')
    openFile('local', '/w/a.md')
    await settle()
    openFile('local', '/w/a.md', 2)
    await settle()
    openFile('local', '/w/b.md')
    await settle()
    expect(active()).toBe('/w/b.md')
    expect(address()).toBe('/files/c1?line=2')
    router.back()
    await settle()
    expect(address()).toBe('/files/c1')
    expect(active()).toBe('/w/a.md')
  })

  it('with some of its query taken away, takes no tab back', async () => {
    await two()
    await go('/sessions/S4?from=notification')
    const reply = later()
    answer(LINK, reply.reply)
    openFile('local', '/w/a.md')
    await router.replace('/sessions/S4')
    await settle()
    expect(active()).toBe('/w/a.md')
    reply.give(code('c1'))
    await settle()
    expect(address()).toBe('/files/c1')
  })

  it('without a tab: none is current, and every part stays as it is (V23)', async () => {
    await two()
    answer('POST /api/files/link/resolve', { status: 404, body: { error: { code: 'LINK_GONE', message: 'gone' } } })
    for (const [to, seen] of [
      ['/', 'empty'],
      ['/files/zz', 'link-gone'],
      ['/sessions/NOPE', 'empty'],
    ] as const) {
      await go(to)
      expect(activeTab.value).toBeNull()
      expect(shown()).toEqual(['S1 S2*', '[S3*]'])
      expect(address()).toBe(to)
      expect(has(seen)).toBe(true)
      // The tab that was shown brings it back.
      showTab(key('S3'))
      await settle()
      expect(active()).toBe('S3')
      expect(address()).toBe('/sessions/S3')
      expect(has('conversation')).toBe(true)
    }
    // Opened from there: last in the current part. And another part is used as it is.
    await go('/')
    openSession('local', 'S4')
    await settle()
    expect(shown()).toEqual(['S1 S2*', '[S3 S4*]'])
    await go('/')
    usePart(partOf('S1'))
    await settle()
    expect(address()).toBe('/sessions/S2')
    expect(tabs.value).toHaveLength(4)
  })
})

describe('kept in this browser (V24)', () => {
  const own = () => JSON.parse(sessionStorage.getItem(TABS_KEY)!)
  const last = () => JSON.parse(localStorage.getItem(TABS_LAST_KEY)!)

  /** Like loading the page again on `at`; `change` is what is kept by then. */
  async function reload(at: string, change: (own: any) => unknown = (o) => o) {
    const kept = change(own())
    wrapper.unmount()
    resetSession()
    resetSessions()
    sessionStorage.setItem(TABS_KEY, JSON.stringify(kept))
    signedInWith(ALL.map((id) => sessionOf(id)))
    await open(at)
  }

  it('loading the page again restores the parts, their sizes and what is current', async () => {
    await two()
    resizeSplit([], 0, 100, { width: 1000, height: 600 })
    usePart(partOf('S1'))
    await settle()
    const before = JSON.parse(JSON.stringify(layout.value))
    expect(own()).toEqual({ v: 2, layout: before, window: '' })
    expect(last()).toEqual({
      tabs: [session('S1'), session('S2'), session('S3')],
      active: key('S2'),
    })
    await reload(address())
    expect(layout.value).toEqual(before)
    expect(active()).toBe('S2')
    // The address decides which is current; a new part takes an id of its own.
    await reload('/sessions/S3')
    expect(shown()).toEqual(['S1 S2*', '[S3*]'])
    const ids = parts.value.map((p) => p.id)
    await split('S1', 'top', partOf('S2'))
    expect(ids).not.toContain(partOf('S1'))
  })

  it.each<[string, (own: any) => unknown]>([
    ['of another window', (o) => ({ ...o, window: 'w2' })],
    ['that cannot be read', (o) => ({ ...o, layout: { ...o.layout, current: 'a999' } })],
    ['of a version not known', (o) => ({ ...o, v: 3 })],
  ])('what is kept %s counts for nothing: as a new window', async (_, change) => {
    await two()
    await reload('/', change)
    expect(shown()).toEqual(['[S1 S2 S3*]'])
    expect(address()).toBe('/sessions/S3')
  })

  it('what was kept before there were parts is one part', async () => {
    await two()
    await reload('/sessions/S2', () => ({ tabs: [session('S2'), session('S1')], active: key('S1') }))
    expect(shown()).toEqual(['[S2* S1]'])
  })

  it('signing out forgets every part, and leaving the page writes none back', async () => {
    answer('POST /api/auth/logout', { status: 204 })
    await two()
    await wrapper.get('[data-test=sign-out]').trigger('click')
    await settle()
    window.dispatchEvent(new Event('pagehide'))
    window.dispatchEvent(new Event('beforeunload'))
    await settle()
    expect(shown()).toEqual(['[]'])
    expect(sessionStorage.getItem(TABS_KEY)).toBeNull()
    expect(localStorage.getItem(TABS_LAST_KEY)).toBeNull()
  })
})

/** Another window, asked about tabs; the test answers, the oldest question first. */
function otherWindow() {
  const asked: [string | null, number | undefined, string][] = []
  const answers: ((taken: boolean) => void)[] = []
  setElsewhere((tab, line, how) => {
    asked.push([nameOf(tab), line, how])
    return new Promise((resolve) => answers.push(resolve))
  })
  const say = async (taken: boolean) => {
    answers.shift()!(taken)
    await settle()
  }
  return { asked, say }
}

const waits = () => has('content-loading') && activeTab.value === null

async function unlock() {
  answer('POST /api/unlock', { status: 204 })
  await wrapper.get('[data-test=lock-password]').setValue('pw')
  await wrapper.get('[data-test=lock-screen] form').trigger('submit')
  await settle()
}

describe('a tab picked that another window may have (V26)', () => {
  it('waits for the answer, only when it is not open here', async () => {
    await two()
    const { asked, say } = otherWindow()
    const before = layout.value
    openSession('local', 'S4')
    await settle()
    expect(asked).toEqual([['S4', undefined, 'click']])
    // What is shown stays meanwhile, and all along when the other window has it.
    expect(has('conversation')).toBe(true)
    await say(true)
    expect(layout.value).toBe(before)
    expect(address()).toBe('/sessions/S3')

    answer(LINK, code('c1'))
    openFile('local', '/w/a.md', 3)
    await say(false)
    expect(asked[1]).toEqual(['/w/a.md', 3, 'click'])
    expect(shown()).toEqual(['S1 S2*', '[S3 /w/a.md*]'])
    expect(address()).toBe('/files/c1?line=3')

    openSession('local', 'S1')
    expect(active()).toBe('S1')
    expect(asked).toHaveLength(2)
  })

  it('the one picked later counts, asked about or not', async () => {
    await two()
    const { say } = otherWindow()
    openSession('local', 'S4')
    openSession('local', 'S5')
    await say(false)
    expect(shown()).toEqual(['S1 S2*', '[S3*]'])
    await say(false)
    expect(shown()).toEqual(['S1 S2*', '[S3 S5*]'])

    openSession('local', 'S4')
    showTab(key('S1'))
    await say(false)
    expect(shown()).toEqual(['[S1* S2]', 'S3 S5*'])
  })

  it('opens when nobody could be asked; with nobody to ask, before openSession returns', async () => {
    await two()
    setElsewhere(async () => {
      throw new Error('closed')
    })
    openSession('local', 'S4')
    await settle()
    expect(active()).toBe('S4')
    setElsewhere(null)
    openSession('local', 'S5')
    expect(active()).toBe('S5')
  })
})

describe("a conversation taking the place of another's tab (PRD-48)", () => {
  async function replace(from: string, to: string) {
    await replaceSessionTab('local', from, to)
    await settle()
  }

  it('not open: in the same place, and back does not lead to the one replaced', async () => {
    await opened('S1', 'S2', 'S3', 'S4')
    await split('S4')
    showTab(key('S1'))
    await settle()
    showTab(key('S2'))
    await settle()
    expect(shown()).toEqual(['[S1 S2* S3]', 'S4*'])
    const { push } = spies()
    await replace('S2', 'S5')
    expect(shown()).toEqual(['[S1 S5* S3]', 'S4*'])
    expect(address()).toBe('/sessions/S5')
    expect(push).not.toHaveBeenCalled()
    router.back()
    await settle()
    expect(address()).toBe('/sessions/S1')
  })

  it('open in another part: goes there, and the tab replaced closes with its empty part', async () => {
    await two()
    const { push, replace: replaced } = spies()
    await replace('S3', 'S1')
    expect(shown()).toEqual(['[S1* S2]'])
    expect(address()).toBe('/sessions/S1')
    // At once, not by way of S2.
    expect(push).not.toHaveBeenCalled()
    expect(replaced).toHaveBeenCalledOnce()
  })

  it('open in another part: a part with other tabs stays', async () => {
    await two()
    showTab(key('S2'))
    await settle()
    await replace('S2', 'S3')
    expect(shown()).toEqual(['S1*', '[S3*]'])
    expect(address()).toBe('/sessions/S3')
  })

  it('open in another window: only the tab replaced closes', async () => {
    await two()
    const { asked, say } = otherWindow()
    void replaceSessionTab('local', 'S3', 'S4')
    await settle()
    expect(asked).toEqual([['S4', undefined, 'click']])
    // What is shown stays until the answer.
    expect(shown()).toEqual(['S1 S2*', '[S3*]'])
    await say(true)
    expect(shown()).toEqual(['[S1 S2*]'])
    expect(address()).toBe('/sessions/S2')
  })

  it('no other window has it: in the same place', async () => {
    await two()
    const { say } = otherWindow()
    void replaceSessionTab('local', 'S3', 'S4')
    await say(false)
    expect(shown()).toEqual(['S1 S2*', '[S4*]'])
  })

  it('removed before the answer: opens where a tab picked would', async () => {
    await opened('S1', 'S2', 'S3')
    showTab(key('S2'))
    await settle()
    const { say } = otherWindow()
    void replaceSessionTab('local', 'S2', 'S4')
    removeSessions(['S2'])
    await settle()
    expect(shown()).toEqual(['[S1 S3*]'])
    await say(false)
    expect(shown()).toEqual(['[S1 S3 S4*]'])
    expect(address()).toBe('/sessions/S4')
  })

  it('another tab picked before the answer, or locked: nothing changes', async () => {
    await opened('S1', 'S2')
    const { say } = otherWindow()
    void replaceSessionTab('local', 'S2', 'S4')
    showTab(key('S1'))
    await say(false)
    expect(shown()).toEqual(['[S1* S2]'])

    void replaceSessionTab('local', 'S1', 'S4')
    lockNow()
    await say(false)
    expect(shown()).toEqual(['[S1* S2]'])
  })
})

describe('an address whose tab another window may have (V31)', () => {
  it.each([
    ['the page loaded', '/sessions/S4', async () => {}],
    ['one gone to', '/', () => go('/sessions/S4')],
    ['a notification', '/', () => go('/sessions/S4?from=notification')],
  ])('%s: asked once, nothing open until the answer', async (_, at, then) => {
    signedInWith(ALL.map((id) => sessionOf(id)))
    const { asked, say } = otherWindow()
    await open(at)
    await then()
    expect(asked).toEqual([['S4', undefined, 'address']])
    expect(tabs.value).toEqual([])
    expect(waits()).toBe(true)
    // As swBridge does once the conversation is on the list.
    await router.replace('/sessions/S4')
    await settle()
    expect(waits()).toBe(true)
    expect(asked).toHaveLength(1)
    await say(false)
    expect(shown()).toEqual(['[S4*]'])
    expect(has('conversation')).toBe(true)
  })

  it('taken: put in here before the answer, it is the current tab and the history as it was', async () => {
    await two()
    const { say } = otherWindow()
    showTab(key('S1'))
    await settle()
    await go('/sessions/S4?from=notification')
    const { push, replace } = spies()
    insertTab(session('S4'), null)
    expect(shown()).toEqual(['[S1 S4* S2]', 'S3*'])
    await settle()
    expect(has('conversation')).toBe(true)
    await say(true)
    expect(shown()).toEqual(['[S1 S4* S2]', 'S3*'])

    // A file the other window spells another way, at a line of its own.
    answer('POST /api/files/link/resolve', { status: 200, body: { machine: 'a', path: 'C:\\W\\a.md' } })
    await go('/m/a/files/zz')
    push.mockClear()
    insertTab(file('c:\\w\\A.md', 'a', 9), null)
    await say(true)
    expect(activeTab.value).toEqual(file('c:\\w\\A.md', 'a', 9))
    expect(address()).toBe('/m/a/files/zz')
    expect(push).not.toHaveBeenCalled()
    expect(replace).not.toHaveBeenCalled()
  })

  it('taken elsewhere: no tab here; one open here is not asked about', async () => {
    await two()
    const { asked, say } = otherWindow()
    await go('/sessions/S1')
    expect(asked).toEqual([])
    expect(active()).toBe('S1')
    await go('/sessions/S4')
    expect(shownSession(router.currentRoute.value)).toBeNull()
    await say(true)
    expect(activeTab.value).toBeNull()
    expect(shown()).toEqual(['[S1* S2]', 'S3*'])
    expect(has('empty')).toBe(true)
    expect(address()).toBe('/sessions/S4')
    expect(shownSession(router.currentRoute.value)).toBeNull()
  })
})

describe('asking about an address (V32)', () => {
  it('not when going back or forward', async () => {
    await opened('S1', 'S2')
    await closeTab(key('S1'))
    const { asked } = otherWindow()
    router.back()
    await settle()
    expect(asked).toEqual([])
    expect(active()).toBe('S1')
  })

  it('an answer for an address left meanwhile does not count', async () => {
    await two()
    const { asked, say } = otherWindow()
    await go('/sessions/S4')
    await go('/sessions/S5')
    expect(asked).toHaveLength(2)
    await say(false)
    expect(tabs.value).toHaveLength(3)
    expect(waits()).toBe(true)
    await say(false)
    expect(shown()).toEqual(['S1 S2*', '[S3 S5*]'])
    await go('/sessions/S4')
    showTab(key('S1'))
    await settle()
    expect(has('content-loading')).toBe(false)
    await say(false)
    expect(active()).toBe('S1')
    expect(tabs.value).toHaveLength(4)
  })

  it('lists read again meanwhile neither ask again nor open it', async () => {
    await two()
    lastSocket().serverOpen()
    lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
    const { asked, say } = otherWindow()
    await go('/sessions/S4')
    removeSessions(['S5'])
    await settle()
    lastSocket().serverSend({
      machine: 'local',
      seq: 1,
      type: 'machine.removed',
      session: null,
      data: { id: 'a' },
    })
    await settle()
    expect(asked).toHaveLength(1)
    expect(waits()).toBe(true)
    // Gone while it was asked about: there is nothing to open.
    removeSessions(['S4'])
    await settle()
    expect(has('empty')).toBe(true)
    await say(false)
    expect(tabs.value).toHaveLength(3)
  })

  it("a file's, once its code is known", async () => {
    await two()
    const reply = later()
    answer('POST /api/files/link/resolve', reply.reply)
    const { asked, say } = otherWindow()
    await go('/files/zz?line=4')
    expect(asked).toEqual([])
    reply.give({ status: 200, body: { machine: 'local', path: '/w/a.md' } })
    await settle()
    expect(asked).toEqual([['/w/a.md', 4, 'address']])
    expect(waits()).toBe(true)
    await say(false)
    expect(shown()).toEqual(['S1 S2*', '[S3 /w/a.md*]'])
  })

  it('not while locked: once unlocked, also when it was locked meanwhile', async () => {
    await two()
    const { asked, say } = otherWindow()
    lockNow()
    await settle()
    await go('/sessions/S4')
    expect(asked).toEqual([])
    await unlock()
    expect(asked).toHaveLength(1)
    lockNow()
    await settle()
    await say(false)
    expect(tabs.value).toHaveLength(3)
    await unlock()
    expect(asked).toHaveLength(2)
    await say(false)
    expect(active()).toBe('S4')
  })

  it('not signed in: not at all', async () => {
    answer('GET /api/auth/state', state(true, false))
    const { asked } = otherWindow()
    await open('/sessions/S4')
    expect(address()).toBe('/login')
    expect(asked).toEqual([])
  })
})

describe('stepping over addresses (V27)', () => {
  /** S1 to S4 visited in that order and the ones in `skipped` in another window since. */
  async function visited(...skipped: string[]) {
    await opened('S1', 'S2', 'S3', 'S4')
    for (const id of skipped) takeTab(key(id))
    await settle()
    setSkipInHistory((t) => skipped.includes(nameOf(t)!))
  }

  it('goes on the same way to the next one that is not', async () => {
    await visited('S2', 'S3')
    router.back()
    await settle()
    expect(address()).toBe('/sessions/S1')
    expect(shown()).toEqual(['[S1* S4]'])
    router.forward()
    await settle()
    expect(address()).toBe('/sessions/S4')
    expect(shown()).toEqual(['[S1 S4*]'])
    // Not asked about one open here.
    insertTab(session('S3'), null)
    await settle()
    await go('/sessions/S1')
    router.back()
    await settle()
    expect(active()).toBe('S3')
  })

  it('with nothing further that way, goes back to the current tab after 300 ms', async () => {
    signedInWith(ALL.map((id) => sessionOf(id)))
    await open('/sessions/S1')
    for (const id of ['S2', 'S3']) await go(`/sessions/${id}`)
    for (const id of ['S1', 'S2']) takeTab(key(id))
    setSkipInHistory((t) => nameOf(t) !== 'S3')
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    const { replace } = spies()
    router.back()
    await settle()
    expect(address()).toBe('/sessions/S1')
    expect(shown()).toEqual(['[S3*]'])
    expect(has('conversation')).toBe(false)
    await vi.advanceTimersByTimeAsync(299)
    expect(replace).not.toHaveBeenCalled()
    await vi.advanceTimersByTimeAsync(1)
    await settle()
    expect(address()).toBe('/sessions/S3')
    expect(replace).toHaveBeenCalledOnce()
    expect(has('conversation')).toBe(true)

    // Picked meanwhile: that one stays.
    await go('/sessions/S5')
    router.back()
    router.back()
    await settle()
    openSession('local', 'S5')
    await vi.advanceTimersByTimeAsync(400)
    await settle()
    expect(address()).toBe('/sessions/S5')
    // Gone from the page before the time is up: nothing is changed any more.
    router.back()
    await settle()
    router.back()
    await settle()
    wrapper.unmount()
    replace.mockClear()
    await vi.advanceTimersByTimeAsync(400)
    expect(replace).not.toHaveBeenCalled()
  })

  it("a file's, once its code is known", async () => {
    answer(LINK, code('c1'))
    serve('/w/a.md', 'hello')
    serveEdit('/w/a.md', 'hello')
    await opened('S1')
    openFile('local', '/w/a.md')
    await settle()
    openSession('local', 'S2')
    await settle()
    takeTab(tabKey(file('/w/a.md')))
    lockNow()
    await settle()
    await unlock()
    setSkipInHistory((t) => t.kind === 'file')
    const reply = later()
    answer('POST /api/files/link/resolve', reply.reply)
    router.back()
    await settle()
    expect(address()).toBe('/files/c1')
    expect(waits()).toBe(true)
    reply.give({ status: 200, body: { machine: 'local', path: '/w/a.md' } })
    await settle()
    expect(address()).toBe('/sessions/S1')
    expect(shown()).toEqual(['[S1* S2]'])
  })

  it('only when going back or forward: one gone to, or loaded, opens', async () => {
    await visited('S2')
    await go('/sessions/S2')
    expect(active()).toBe('S2')
    wrapper.unmount()
    sessionStorage.clear()
    localStorage.clear()
    const asked = vi.fn(() => true)
    setSkipInHistory(asked)
    await open('/sessions/S2')
    expect(shown()).toEqual(['[S2*]'])
    expect(asked).not.toHaveBeenCalled()
  })
})
