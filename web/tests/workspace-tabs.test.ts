import { describe, expect, it, vi } from 'vitest'
import { resetSession, session as appSession } from '../src/session'
import { removeSessions, resetSessions } from '../src/sessions'
import type { MachineView, Session } from '../src/api'
import FileTab from '../src/components/files/FileTab.vue'
import { peekConversation } from '../src/conversations'
import { lockNow, lockState } from '../src/lock'
import {
  activeTab,
  closeTab,
  currentPart,
  fileModeOf,
  moveTab,
  openFile,
  openTerminal,
  parts,
  setCloseGuard,
  setFileMode,
  TABS_KEY,
  TABS_LAST_KEY,
  tabKey,
  tabs,
  type Tab,
} from '../src/workspace/tabs'
import { serveEdit } from './file-tab-helpers'
import {
  answer,
  aTerminal,
  calls,
  error,
  lastSocket,
  later,
  open,
  router,
  sessionOf,
  settle,
  signOut,
  state,
  useFakeCore,
  wrapper,
} from './harness'

vi.mock('../src/terminal/xterm', async () => await import('./fake-xterm'))

useFakeCore()

const agent = {
  id: 'A1',
  name: 'work',
  kind: 'claude',
  kindName: 'Claude Code',
  isDefaultDir: true,
  dirPath: '/h/.claude',
  status: 'ok',
  hint: null,
}
const hello = { machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } }

function signedInWith(sessions: Session[]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents: [agent] } })
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  for (const s of sessions) answer(`GET /api/sessions/${s.id}/items`, 'pending')
}

function servedFile(path: string, text = 'x') {
  const raw = new TextEncoder().encode(text)
  const size = String(raw.length)
  answer(`GET /api/files/content?path=${encodeURIComponent(path)}&offset=0`, {
    status: 200,
    headers: { 'X-File-Size': size, 'X-File-Mtime': '1', 'X-File-Kind': 'text', 'X-File-Encoding': 'utf-8' },
    raw,
  })
  answer('POST /api/files/watch', { status: 200, body: { lease: 'L1', watching: [path], fallback: [] } })
  answer('POST /api/files/stat', {
    status: 200,
    body: { items: [{ path, kind: 'file', size: raw.length, mtime: 1 }] },
  })
  serveEdit(path, text)
}

const session = (id: string, machine = 'local'): Tab => ({ kind: 'session', machine, id })
const ids = () => tabs.value.map((t) => (t.kind === 'file' ? t.path : t.id))
const currentId = () => {
  const t = activeTab.value
  return t === null ? null : t.kind === 'file' ? t.path : t.id
}
const path = () => router.currentRoute.value.path
const card = (id: string) => wrapper.get(`[data-test=session][href="/sessions/${id}"]`)
const empty = () => wrapper.find('[data-test=empty]').exists()
const gone = () => wrapper.find('[data-test=conversation-gone]')

async function go(to: string) {
  await router.push(to)
  await settle()
}

async function removed(id: string, seq: number) {
  lastSocket().serverSend({ machine: 'local', seq, type: 'session.removed', session: id, data: {} })
  await settle()
}

async function threeOpen(...more: string[]) {
  signedInWith(['S1', 'S2', 'S3', ...more].map((id) => sessionOf(id)))
  await open('/')
  lastSocket().serverOpen()
  lastSocket().serverSend(hello)
  for (const id of ['S1', 'S2', 'S3']) await go(`/sessions/${id}`)
  expect(ids()).toEqual(['S1', 'S2', 'S3'])
}

describe('a terminal', () => {
  const terminal = (id: string, machine = 'local'): Tab => ({ kind: 'terminal', machine, id })
  const remote: MachineView = {
    id: 'a',
    name: 'box',
    target: 'wc@box',
    os: 'linux',
    state: 'connected',
    reason: null,
    actions: [],
    warnings: [],
    compatible: true,
    remoteVersion: '0.21.0',
    remoteApi: 1,
    features: ['terminals'],
  }
  const listOf = (...list: string[]) => ({
    status: 200,
    body: { terminals: list.map((id) => aTerminal(id)) },
  })
  const say = async (type: string, data: unknown) => {
    lastSocket().serverSend({ machine: 'local', seq: 50, type, session: null, data })
    await settle()
  }

  async function openAt(address: string) {
    signedInWith([sessionOf('S1')])
    answer('GET /api/terminals', listOf('T1', 'T2'))
    answer('GET /api/machines', { status: 200, body: { machines: [remote], configHosts: [] } })
    const none = { sessions: [], seq: 0, run: 'A' }
    answer('GET /api/machines/a/api/sessions', { status: 200, body: none })
    answer('GET /api/machines/a/api/agents', { status: 200, body: { agents: [] } })
    answer('GET /api/machines/a/api/quotas', { status: 200, body: { seq: 0, quotas: [] } })
    answer('GET /api/machines/a/api/terminals', listOf('T1'))
    await open(address)
    lastSocket().serverOpen()
    lastSocket().serverSend(hello)
  }

  it('opens by its address or picked, here and on another machine, and Back goes back', async () => {
    await openAt('/terminals/T1')
    expect(activeTab.value).toEqual(terminal('T1'))
    openTerminal('a', 'T1')
    await settle()
    expect(path()).toBe('/m/a/terminals/T1')
    await go('/sessions/S1')
    expect(tabs.value).toEqual([terminal('T1'), terminal('T1', 'a'), session('S1')])

    router.back()
    await settle()
    expect(activeTab.value).toEqual(terminal('T1', 'a'))
    await vi.waitFor(() => expect(wrapper.find('[data-test=terminal-tab]').exists()).toBe(true))
  })

  it('splits, and is where it was when the page is loaded again', async () => {
    await openAt('/terminals/T1')
    openTerminal('local', 'T2')
    await settle()
    moveTab(tabKey(terminal('T2')), { part: currentPart.value, side: 'right' })
    await settle()
    await vi.waitFor(() => expect(wrapper.findAll('[data-test=terminal-tab]')).toHaveLength(2))
    const before = parts.value

    wrapper.unmount()
    resetSessions()
    resetSession()
    await open('/terminals/T2')
    expect(parts.value.map((p) => p.tabs)).toEqual(before.map((p) => p.tabs))
    expect(activeTab.value).toEqual(terminal('T2'))
  })

  it('closes its tab when it is removed, or its machine is', async () => {
    await openAt('/terminals/T1')
    openTerminal('a', 'T1')
    await settle()
    await go('/terminals/T2')
    await say('terminal.removed', { id: 'T2' })
    expect(tabs.value).toEqual([terminal('T1'), terminal('T1', 'a')])
    expect(gone().exists()).toBe(false)
    await say('machine.removed', { id: 'a' })
    expect(tabs.value).toEqual([terminal('T1')])
    expect(path()).toBe('/terminals/T1')

    await go('/terminals/T9')
    expect(tabs.value).toEqual([terminal('T1')])
  })
})

describe('opening and switching', () => {
  it('a conversation picked in the sidebar opens as a tab, or goes to its tab', async () => {
    signedInWith([sessionOf('S2'), sessionOf('S1')])
    await open('/')
    expect(tabs.value).toEqual([])
    expect(activeTab.value).toBeNull()

    await card('S1').trigger('click')
    await settle()
    expect(tabs.value).toEqual([session('S1')])
    expect(activeTab.value).toEqual(session('S1'))
    expect(path()).toBe('/sessions/S1')

    await card('S2').trigger('click')
    await settle()
    expect(ids()).toEqual(['S1', 'S2'])
    expect(currentId()).toBe('S2')

    await card('S1').trigger('click')
    await settle()
    expect(ids()).toEqual(['S1', 'S2'])
    expect(currentId()).toBe('S1')
    expect(path()).toBe('/sessions/S1')
  })

  it('a new tab opens on the right of the current one, or last when there is none', async () => {
    await threeOpen('S4', 'S5')
    await go('/sessions/S1')
    await go('/sessions/S4')
    expect(ids()).toEqual(['S1', 'S4', 'S2', 'S3'])
    expect(currentId()).toBe('S4')

    await go('/')
    expect(activeTab.value).toBeNull()
    expect(ids()).toEqual(['S1', 'S4', 'S2', 'S3'])
    await go('/sessions/S5')
    expect(ids()).toEqual(['S1', 'S4', 'S2', 'S3', 'S5'])
  })

  it('a conversation not on the loaded list opens no tab', async () => {
    signedInWith([sessionOf('S1')])
    await open('/sessions/S1')
    await go('/sessions/NOPE')
    expect(ids()).toEqual(['S1'])
    expect(activeTab.value).toBeNull()
    expect(path()).toBe('/sessions/NOPE')
    expect(empty()).toBe(true)
  })

  it('moving a tab keeps the current one', async () => {
    await threeOpen()
    moveTab(tabKey(session('S1')), { part: currentPart.value, index: 2 })
    expect(ids()).toEqual(['S2', 'S3', 'S1'])
    moveTab(tabKey(session('S1')), { part: currentPart.value, index: 0 })
    expect(ids()).toEqual(['S1', 'S2', 'S3'])
    expect(currentId()).toBe('S3')
  })
})

describe('closing', () => {
  it('the current tab gives way to its right, else its left, else /', async () => {
    await threeOpen()
    await go('/sessions/S2')
    closeTab(tabKey(session('S2')))
    await settle()
    expect(ids()).toEqual(['S1', 'S3'])
    expect(currentId()).toBe('S3')
    expect(path()).toBe('/sessions/S3')

    closeTab(tabKey(session('S3')))
    await settle()
    expect(currentId()).toBe('S1')
    expect(path()).toBe('/sessions/S1')

    closeTab(tabKey(session('S1')))
    await settle()
    expect(tabs.value).toEqual([])
    expect(path()).toBe('/')
    expect(empty()).toBe(true)
    expect(calls.filter((c) => c.method === 'POST' && c.path.endsWith('/end'))).toEqual([])
  })

  it('another tab closes without the address moving', async () => {
    await threeOpen()
    const replace = vi.spyOn(router, 'replace')
    closeTab(tabKey(session('S1')))
    await settle()
    expect(ids()).toEqual(['S2', 'S3'])
    expect(path()).toBe('/sessions/S3')
    expect(replace).not.toHaveBeenCalled()
  })
})

describe('asked before closing', () => {
  function guard() {
    const asked: string[] = []
    const answers: ((may: boolean) => void)[] = []
    setCloseGuard((t) => {
      asked.push(t.kind === 'file' ? t.path : t.id)
      return new Promise((resolve) => answers.push(resolve))
    })
    return { asked, answer: (may: boolean) => answers.shift()!(may) }
  }

  it('without a guard the tab is closed before closeTab returns', async () => {
    await threeOpen()
    setCloseGuard(null)
    const done = closeTab(tabKey(session('S1')))
    expect(ids()).toEqual(['S2', 'S3'])
    expect(await done).toBe(true)
    expect(await closeTab(tabKey(session('S1')))).toBe(false)
  })

  it('closes once the guard says yes, stays when it says no, and is asked once at a time', async () => {
    await threeOpen()
    const { asked, answer: say } = guard()
    const no = closeTab(tabKey(session('S3')))
    const again = closeTab(tabKey(session('S3')))
    await settle()
    expect(asked).toEqual(['S3'])
    expect(ids()).toEqual(['S1', 'S2', 'S3'])
    say(false)
    expect(await no).toBe(false)
    expect(await again).toBe(false)
    expect(ids()).toEqual(['S1', 'S2', 'S3'])
    expect(path()).toBe('/sessions/S3')

    const yes = closeTab(tabKey(session('S3')))
    expect(asked).toEqual(['S3', 'S3'])
    say(true)
    expect(await yes).toBe(true)
    await settle()
    expect(ids()).toEqual(['S1', 'S2'])
    expect(path()).toBe('/sessions/S2')
  })

  it('by the ×, a middle click and the × in the list', async () => {
    await threeOpen()
    const { asked } = guard()
    await wrapper.findAll('[data-test=tab-close]')[0]!.trigger('click')
    await wrapper.findAll('[data-test=tab]')[1]!.trigger('auxclick', { button: 1 })
    await wrapper.findAll('[data-test=tab-list-close]')[2]!.trigger('click')
    expect(asked).toEqual(['S1', 'S2', 'S3'])
    expect(ids()).toEqual(['S1', 'S2', 'S3'])
  })

  it('not when its conversation is deleted, also while it is asked', async () => {
    await threeOpen()
    const { asked, answer: say } = guard()
    await removed('S1', 1)
    expect(ids()).toEqual(['S2', 'S3'])
    expect(asked).toEqual([])
    const closing = closeTab(tabKey(session('S2')))
    await removed('S2', 2)
    expect(ids()).toEqual(['S3'])
    say(true)
    expect(await closing).toBe(false)
    expect(ids()).toEqual(['S3'])
  })
})

describe('back and forward', () => {
  it('go between the tabs visited, and open a tab closed since', async () => {
    signedInWith([sessionOf('S1'), sessionOf('S2')])
    await open('/')
    await card('S1').trigger('click')
    await settle()
    await card('S2').trigger('click')
    await settle()

    router.back()
    await settle()
    expect(currentId()).toBe('S1')
    expect(path()).toBe('/sessions/S1')
    router.forward()
    await settle()
    expect(currentId()).toBe('S2')

    closeTab(tabKey(session('S1')))
    await settle()
    expect(ids()).toEqual(['S2'])
    router.back()
    await settle()
    expect(path()).toBe('/sessions/S1')
    expect(ids()).toEqual(['S2', 'S1'])
    expect(currentId()).toBe('S1')
  })
})

describe('a conversation gone', () => {
  it("another tab's conversation gone: its tab closes, the address stays", async () => {
    await threeOpen()
    await go('/sessions/S2')
    const replace = vi.spyOn(router, 'replace')
    await removed('S1', 1)
    expect(ids()).toEqual(['S2', 'S3'])
    expect(path()).toBe('/sessions/S2')
    expect(replace).not.toHaveBeenCalled()
  })

  it('the current one gives way to its right, replacing the address once, with no note', async () => {
    await threeOpen()
    await go('/sessions/S2')
    const replace = vi.spyOn(router, 'replace')
    await removed('S2', 1)
    expect(ids()).toEqual(['S1', 'S3'])
    expect(currentId()).toBe('S3')
    expect(path()).toBe('/sessions/S3')
    expect(replace).toHaveBeenCalledOnce()
    expect(gone().exists()).toBe(false)
  })

  it('two tabs side by side gone at once: the current one gives way to one still there', async () => {
    await threeOpen()
    await go('/sessions/S1')
    removeSessions(['S1', 'S2'])
    await settle()
    expect(ids()).toEqual(['S3'])
    expect(path()).toBe('/sessions/S3')
    expect(currentId()).toBe('S3')
  })

  it('the only tab gone goes to /', async () => {
    signedInWith([sessionOf('S1')])
    await open('/sessions/S1')
    lastSocket().serverOpen()
    lastSocket().serverSend(hello)
    await removed('S1', 1)
    expect(tabs.value).toEqual([])
    expect(path()).toBe('/')
    expect(empty()).toBe(true)
  })

  it('waits for the list', async () => {
    let give!: (r: { status: number; body: unknown }) => void
    signedInWith([])
    answer('GET /api/sessions', { later: new Promise((resolve) => (give = resolve)) })
    answer('GET /api/sessions/S1/items', 'pending')
    await open('/sessions/S1')
    expect(ids()).toEqual(['S1'])
    expect(currentId()).toBe('S1')
    give({ status: 200, body: { sessions: [sessionOf('S2')], seq: 0, run: 'R' } })
    await settle()
    expect(tabs.value).toEqual([])
    expect(path()).toBe('/')
  })
})

describe('back from the lock', () => {
  async function lockedOn(current: string, opened: string[]) {
    const sessions = opened.map((id) => sessionOf(id))
    signedInWith(sessions)
    await open('/')
    lastSocket().serverOpen()
    lastSocket().serverSend(hello)
    for (const id of opened) await go(`/sessions/${id}`)
    await go(`/sessions/${current}`)
    lockNow()
    await settle()
  }

  async function unlockWith(sessions: Session[]) {
    answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
    answer('POST /api/unlock', { status: 204 })
    await wrapper.get('[data-test=lock-password]').setValue('pw')
    await wrapper.get('[data-test=lock-screen] form').trigger('submit')
    await settle()
  }

  it('the current conversation gone: to its right, saying so above it', async () => {
    await lockedOn('S2', ['S1', 'S2', 'S3'])
    expect(ids()).toEqual(['S1', 'S2', 'S3'])
    const replace = vi.spyOn(router, 'replace')
    await unlockWith([sessionOf('S1'), sessionOf('S3')])
    expect(ids()).toEqual(['S1', 'S3'])
    expect(currentId()).toBe('S3')
    expect(path()).toBe('/sessions/S3')
    expect(replace).toHaveBeenCalledOnce()
    expect(lockState.returnedFromLock).toBe(false)
    expect(gone().attributes('role')).toBe('status')
    expect(gone().text()).toBe('That conversation no longer exists.')
    const conversation = wrapper.get('[data-test=conversation]').element
    expect(
      gone().element.compareDocumentPosition(conversation) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy()
    await go('/sessions/S1')
    expect(gone().exists()).toBe(false)
  })

  it('the only tab gone: to /, saying so above the empty state', async () => {
    await lockedOn('S1', ['S1'])
    await unlockWith([])
    expect(path()).toBe('/')
    expect(gone().text()).toBe('That conversation no longer exists.')
    expect(empty()).toBe(true)
  })

  it('still there: nothing moves and nothing is said', async () => {
    await lockedOn('S2', ['S1', 'S2'])
    const replace = vi.spyOn(router, 'replace')
    await unlockWith([sessionOf('S1'), sessionOf('S2')])
    expect(path()).toBe('/sessions/S2')
    expect(ids()).toEqual(['S1', 'S2'])
    expect(replace).not.toHaveBeenCalled()
    expect(gone().exists()).toBe(false)
    expect(lockState.returnedFromLock).toBe(false)
  })
})

describe('another machine removed', () => {
  const box: MachineView = {
    id: 'a',
    name: 'box',
    target: 'wc@box',
    os: 'linux',
    state: 'connected',
    reason: null,
    actions: [],
    warnings: [],
    compatible: true,
    remoteVersion: '0.8.0',
    remoteApi: 1,
  }

  function withMachineA(machines: unknown = { status: 200, body: { machines: [box], configHosts: [] } }) {
    signedInWith([sessionOf('L1')])
    answer('GET /api/machines', machines as never)
    answer('GET /api/machines/a/api/sessions', {
      status: 200,
      body: { sessions: [sessionOf('S1'), sessionOf('S2')], seq: 0, run: 'Ra' },
    })
    answer('GET /api/machines/a/api/agents', { status: 200, body: { agents: [agent] } })
    answer('GET /api/machines/a/api/sessions/S1/items', 'pending')
    answer('GET /api/machines/a/api/sessions/S2/items', 'pending')
  }

  it("closes every tab of the machine, the current one giving way", async () => {
    withMachineA()
    await open('/sessions/L1')
    await go('/m/a/sessions/S1')
    await go('/m/a/sessions/S2')
    expect(tabs.value).toEqual([session('L1'), session('S1', 'a'), session('S2', 'a')])
    lastSocket().serverOpen()
    lastSocket().serverSend({ ...hello, data: { run: 'R', machines: { a: 'Ra' } } })
    lastSocket().serverSend({
      machine: 'local',
      seq: 1,
      type: 'machine.removed',
      session: null,
      data: { id: 'a' },
    })
    await settle()
    expect(tabs.value).toEqual([session('L1')])
    expect(path()).toBe('/sessions/L1')
  })

  it("the machine's current tab gives way past its other tabs", async () => {
    withMachineA()
    await open('/sessions/L1')
    await go('/m/a/sessions/S1')
    await go('/m/a/sessions/S2')
    await go('/m/a/sessions/S1')
    lastSocket().serverOpen()
    lastSocket().serverSend({ ...hello, data: { run: 'R', machines: { a: 'Ra' } } })
    lastSocket().serverSend({
      machine: 'local',
      seq: 1,
      type: 'machine.removed',
      session: null,
      data: { id: 'a' },
    })
    await settle()
    expect(tabs.value).toEqual([session('L1')])
    expect(path()).toBe('/sessions/L1')
  })

  it('not before the machines are read', async () => {
    withMachineA('pending')
    await open('/m/a/sessions/S1')
    expect(tabs.value).toEqual([session('S1', 'a')])
  })
})

describe('the conversation cache', () => {
  it('keeps every conversation open as a tab, and 20 once they are closed', async () => {
    const all = Array.from({ length: 25 }, (_, i) => `E${i + 1}`)
    signedInWith(all.map((id) => sessionOf(id)))
    for (const id of all) {
      answer(`GET /api/sessions/${id}/items`, {
        status: 200,
        body: {
          items: [{ type: 'user', text: `hi ${id}` }],
          unavailable: false,
          session: sessionOf(id),
          pending: [],
          queued: [],
          turnRunning: false,
          seq: 0,
          model: null,
          mode: null,
          models: [],
          modes: [],
        },
      })
    }
    await open('/')
    for (const id of all) {
      await go(`/sessions/${id}`)
      expect(wrapper.find('[data-test=items-loading]').exists()).toBe(false)
      expect(wrapper.text()).toContain(`hi ${id}`)
    }
    expect(all.filter((id) => peekConversation(id) !== null)).toHaveLength(25)

    for (const t of [...tabs.value]) {
      closeTab(tabKey(t))
      await settle()
    }
    expect(path()).toBe('/')
    expect(all.filter((id) => peekConversation(id) !== null)).toHaveLength(20)
  })
})

describe('kept in this browser', () => {
  const own = () => sessionStorage.getItem(TABS_KEY)
  const last = () => localStorage.getItem(TABS_LAST_KEY)
  const ownPart = () => {
    const { v, layout, window } = JSON.parse(own()!)
    expect({ v, window }).toEqual({ v: 2, window: '' })
    expect(layout.root.kind).toBe('part')
    expect(layout.current).toBe(layout.root.id)
    return { tabs: layout.root.tabs, active: layout.root.active }
  }
  const kept = (tabsKept: Tab[], active: Tab | null) =>
    JSON.stringify({ tabs: tabsKept, active: active && tabKey(active) })

  function reload() {
    wrapper.unmount()
    resetSession()
    resetSessions()
  }

  it('every change is written to both', async () => {
    await threeOpen()
    const file: Tab = { kind: 'file', machine: 'local', path: '/w/a.md', line: 3 }
    const all = {
      tabs: [session('S1'), session('S2'), session('S3')],
      active: tabKey(session('S3')),
    }
    expect(ownPart()).toEqual(all)
    expect(JSON.parse(last()!)).toEqual(all)
    await go('/sessions/S1')
    expect(ownPart().active).toBe(tabKey(session('S1')))
    expect(JSON.parse(last()!).active).toBe(tabKey(session('S1')))
    moveTab(tabKey(session('S1')), { part: currentPart.value, index: 2 })
    await settle()
    expect(JSON.parse(last()!).tabs).toEqual([session('S2'), session('S3'), session('S1')])
    closeTab(tabKey(session('S2')))
    await settle()
    expect(ownPart().tabs).toEqual([session('S3'), session('S1')])
    reload()
    sessionStorage.setItem(TABS_KEY, kept([session('S1'), file], null))
    signedInWith([sessionOf('S1')])
    await open('/')
    moveTab(tabKey(file), { part: currentPart.value, index: 0 })
    await settle()
    expect(ownPart()).toEqual({ tabs: [file, session('S1')], active: null })
    expect(JSON.parse(last()!)).toEqual({ tabs: [file, session('S1')], active: null })
  })

  it("loading the page again restores this window's tabs", async () => {
    await threeOpen()
    reload()
    signedInWith([sessionOf('S1'), sessionOf('S2'), sessionOf('S3')])
    await open('/sessions/S2')
    expect(ids()).toEqual(['S1', 'S2', 'S3'])
    expect(currentId()).toBe('S2')

    reload()
    signedInWith([sessionOf('S1'), sessionOf('S2'), sessionOf('S3')])
    await open('/')
    expect(ids()).toEqual(['S1', 'S2', 'S3'])
    expect(activeTab.value).toBeNull()
    expect(path()).toBe('/')
  })

  it("a new window starts from the window changed last, at its current tab", async () => {
    await threeOpen()
    await go('/sessions/S2')
    reload()
    sessionStorage.clear()
    signedInWith([sessionOf('S1'), sessionOf('S2'), sessionOf('S3')])
    await open('/')
    expect(ids()).toEqual(['S1', 'S2', 'S3'])
    expect(path()).toBe('/sessions/S2')
    expect(currentId()).toBe('S2')
  })

  it("another window's later changes do not change this window's", async () => {
    await threeOpen()
    localStorage.setItem(TABS_LAST_KEY, kept([session('S9')], session('S9')))
    reload()
    signedInWith([sessionOf('S1'), sessionOf('S2'), sessionOf('S3')])
    await open('/')
    expect(ids()).toEqual(['S1', 'S2', 'S3'])
    expect(path()).toBe('/')
  })

  it('what cannot be read is left out', async () => {
    sessionStorage.setItem(TABS_KEY, '{not json')
    localStorage.setItem(
      TABS_LAST_KEY,
      JSON.stringify({
        tabs: [
          { kind: 'session', machine: 'local', id: 'S1' },
          { kind: 'folder', machine: 'local', path: '/w' },
          { kind: 'session', machine: 'local' },
          { kind: 'file', machine: 'local', path: '/w/a.md', line: 0 },
          'S2',
        ],
        active: 5,
      }),
    )
    signedInWith([sessionOf('S1')])
    await open('/')
    expect(tabs.value).toEqual([session('S1')])
    expect(path()).toBe('/')
  })

  it("keeps a file's mode, and takes one it does not know for none", async () => {
    const at = (path: string, more = {}) => ({ kind: 'file', machine: 'local', path, ...more })
    const reopen = async () => {
      signedInWith([])
      await open('/')
    }
    sessionStorage.setItem(
      TABS_KEY,
      JSON.stringify({ tabs: [at('/w/a.md', { line: 3 }), at('/w/b.md', { mode: 'both' })], active: null }),
    )
    await reopen()
    expect(tabs.value).toEqual([at('/w/a.md', { line: 3 }), at('/w/b.md')])
    expect(fileModeOf('local', '/w/a.md')).toBe('view')
    expect(fileModeOf('local', '/w/none.md')).toBe('view')

    setFileMode('local', '/w/a.md', 'edit')
    setFileMode('local', '/w/none.md', 'edit')
    await settle()
    const edited = [at('/w/a.md', { line: 3, mode: 'edit' }), at('/w/b.md')]
    expect(ownPart().tabs).toEqual(edited)
    expect(JSON.parse(last()!).tabs).toEqual(edited)
    reload()
    await reopen()
    expect(tabs.value).toEqual(edited)
    expect(fileModeOf('local', '/w/a.md')).toBe('edit')

    setFileMode('local', '/w/a.md', 'view')
    await settle()
    expect(ownPart().tabs).toEqual([at('/w/a.md', { line: 3 }), at('/w/b.md')])
  })

  it('signing out forgets them', async () => {
    answer('POST /api/auth/logout', { status: 204 })
    await threeOpen()
    expect(own()).not.toBeNull()
    await signOut()
    expect(path()).toBe('/login')
    expect(own()).toBeNull()
    expect(last()).toBeNull()
    expect(tabs.value).toEqual([])

    answer('GET /api/auth/state', state(true, true))
    reload()
    await open('/')
    expect(tabs.value).toEqual([])
  })

  it('being signed out by the core forgets them too', async () => {
    answer('POST /api/auth/logout', error(401, 'UNAUTHORIZED', 'Sign in first.'))
    await threeOpen()
    await signOut()
    expect(path()).toBe('/login')
    expect(own()).toBeNull()
    expect(last()).toBeNull()
    expect(tabs.value).toEqual([])
  })

  it('nothing is kept on the sign-in page', async () => {
    answer('GET /api/auth/state', state(true, false))
    await open('/sessions/S1')
    expect(path()).toBe('/login')
    expect(own()).toBeNull()
    expect(last()).toBeNull()
    expect(tabs.value).toEqual([])
  })
})

describe('files', () => {
  const windowsBox: MachineView = {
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
  const linkPosts = () => calls.filter((c) => c.method === 'POST' && c.path === '/api/files/link')
  const resolvePosts = () =>
    calls.filter((c) => c.method === 'POST' && c.path === '/api/files/link/resolve')
  const file = (path: string, machine = 'local', line?: number): Tab =>
    line === undefined ? { kind: 'file', machine, path } : { kind: 'file', machine, path, line }

  async function withBox(at = '/sessions/S1') {
    signedInWith([sessionOf('S1')])
    answer('GET /api/machines', { status: 200, body: { machines: [windowsBox], configHosts: [] } })
    answer('GET /api/machines/a/api/sessions', {
      status: 200,
      body: { sessions: [], seq: 0, run: 'Ra' },
    })
    answer('GET /api/machines/a/api/agents', { status: 200, body: { agents: [] } })
    await open(at)
  }

  it('opens a file as a tab with its code in the address, once per file', async () => {
    answer(
      'POST /api/files/link',
      { status: 200, body: { code: 'c1' } },
      { status: 200, body: { code: 'c2' } },
      { status: 200, body: { code: 'c3' } },
    )
    await withBox()
    openFile('local', '/w/a.md')
    await settle()
    expect(linkPosts().map((c) => JSON.parse(c.body!))).toEqual([
      { machine: 'local', path: '/w/a.md' },
    ])
    expect(router.currentRoute.value.fullPath).toBe('/files/c1')
    expect(activeTab.value).toEqual(file('/w/a.md'))

    openFile('a', 'C:\\W\\A.md', 3)
    await settle()
    expect(router.currentRoute.value.fullPath).toBe('/m/a/files/c2?line=3')
    expect(activeTab.value).toEqual(file('C:\\W\\A.md', 'a', 3))

    openFile('a', 'c:/w/a.md', 7)
    await settle()
    expect(tabs.value).toEqual([session('S1'), file('/w/a.md'), file('C:\\W\\A.md', 'a', 7)])
    expect(router.currentRoute.value.fullPath).toBe('/m/a/files/c2?line=7')
    expect(linkPosts()).toHaveLength(2)

    await go('/sessions/S1')
    openFile('local', '/w/a.md')
    await settle()
    expect(router.currentRoute.value.fullPath).toBe('/files/c1')
    expect(linkPosts()).toHaveLength(2)
    expect(router.currentRoute.value.fullPath).not.toContain('a.md')
  })

  it('each has its own mode, whichever is gone to and at whichever line', async () => {
    const code = (c: string) => ({ status: 200, body: { code: c } })
    answer('POST /api/files/link', code('ca'), code('cb'))
    signedInWith([])
    await open('/')
    for (const path of ['/w/a.md', '/w/b.md']) {
      servedFile(path)
      openFile('local', path)
      await settle()
    }
    setFileMode('local', '/w/a.md', 'edit')
    const modes = () => ['/w/a.md', '/w/b.md'].map((path) => fileModeOf('local', path))
    for (const [path, line] of [['/w/a.md', 4], ['/w/b.md', 2], ['/w/a.md', 9]] as const) {
      openFile('local', path, line)
      await settle()
      expect(activeTab.value).toMatchObject({ path, line })
      expect(modes()).toEqual(['edit', 'view'])
    }
  })

  it('an address opens its file once its code is read', async () => {
    servedFile('/w/b.txt')
    const reply = later()
    answer('POST /api/files/link/resolve', reply.reply)
    signedInWith([])
    await open('/files/zz')
    expect(resolvePosts().map((c) => JSON.parse(c.body!))).toEqual([{ code: 'zz' }])
    expect(wrapper.get('[data-test=content-loading]').text()).toBe('Loading…')
    reply.give({ status: 200, body: { machine: 'local', path: '/w/b.txt' } })
    await settle()
    expect(activeTab.value).toEqual(file('/w/b.txt'))
    const tab = wrapper.findComponent(FileTab)
    expect(tab.props()).toEqual({ machine: 'local', path: '/w/b.txt', line: undefined })
    expect(resolvePosts()).toHaveLength(1)
  })

  it('the line of the address is taken when it is a whole number', async () => {
    answer('POST /api/files/link/resolve', {
      status: 200,
      body: { machine: 'local', path: '/w/b.txt' },
    })
    signedInWith([])
    await open('/files/zz?line=0')
    expect(activeTab.value).toEqual(file('/w/b.txt'))
    await go('/files/zz?line=12')
    expect(activeTab.value).toEqual(file('/w/b.txt', 'local', 12))
  })

  it('a code that no longer works opens nothing', async () => {
    answer('POST /api/files/link/resolve', error(404, 'LINK_GONE', 'gone'))
    signedInWith([])
    await open('/files/zz')
    expect(wrapper.get('[data-test=link-gone]').text()).toBe('This link no longer works.')
    expect(tabs.value).toEqual([])
    expect(wrapper.find('[data-test=unreachable]').exists()).toBe(false)
  })

  it("can't reach the core: asked again once it answers", async () => {
    answer('POST /api/files/link/resolve', 'network-error', {
      status: 200,
      body: { machine: 'local', path: '/w/b.txt' },
    })
    signedInWith([])
    await open('/files/zz')
    expect(wrapper.find('[data-test=unreachable]').exists()).toBe(true)
    expect(tabs.value).toEqual([])
    appSession.phase = 'ready'
    await settle()
    expect(resolvePosts()).toHaveLength(2)
    expect(activeTab.value).toEqual(file('/w/b.txt'))
  })

  it("another machine's code on a machine's address no longer works", async () => {
    answer('POST /api/files/link/resolve', {
      status: 200,
      body: { machine: 'local', path: '/w/b.txt' },
    })
    await withBox('/m/a/files/zz')
    expect(wrapper.get('[data-test=link-gone]').text()).toBe('This link no longer works.')
    expect(tabs.value).toEqual([])
  })

  it("a file's tab stays when lists change; locking forgets the codes", async () => {
    servedFile('/w/a.md')
    answer('POST /api/files/link', { status: 200, body: { code: 'c1' } })
    await withBox()
    lastSocket().serverOpen()
    lastSocket().serverSend({ ...hello, data: { run: 'R', machines: { a: 'Ra' } } })
    openFile('local', '/w/a.md')
    await settle()
    await removed('S1', 1)
    expect(tabs.value).toEqual([file('/w/a.md')])
    expect(path()).toBe('/files/c1')

    await go('/')
    lockNow()
    await settle()
    answer('POST /api/unlock', { status: 204 })
    await wrapper.get('[data-test=lock-password]').setValue('pw')
    await wrapper.get('[data-test=lock-screen] form').trigger('submit')
    await settle()
    expect(tabs.value).toEqual([file('/w/a.md')])
    openFile('local', '/w/a.md')
    await settle()
    expect(linkPosts()).toHaveLength(2)
  })

  it("a machine removed closes its files' tabs", async () => {
    answer(
      'POST /api/files/link',
      { status: 200, body: { code: 'c1' } },
      { status: 200, body: { code: 'c2' } },
    )
    await withBox()
    lastSocket().serverOpen()
    lastSocket().serverSend({ ...hello, data: { run: 'R', machines: { a: 'Ra' } } })
    openFile('a', 'C:\\w\\a.md')
    await settle()
    openFile('local', '/w/a.md')
    await settle()
    expect(tabs.value).toHaveLength(3)
    const asked = vi.fn(async () => false)
    setCloseGuard(asked)
    lastSocket().serverSend({
      machine: 'local',
      seq: 1,
      type: 'machine.removed',
      session: null,
      data: { id: 'a' },
    })
    await settle()
    expect(tabs.value).toEqual([session('S1'), file('/w/a.md')])
    expect(path()).toBe('/files/c2')
    expect(asked).not.toHaveBeenCalled()
  })
})
