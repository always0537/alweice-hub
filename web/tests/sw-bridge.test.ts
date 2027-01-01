// jsdom has no service workers.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { effectScope, nextTick, type EffectScope } from 'vue'
import { createMemoryHistory, type Router } from 'vue-router'
import App from '../src/App.vue'
import type { MachineView, Session } from '../src/api'
import { transfersView } from '../src/files/transfersView'
import { goneNoticeAt } from '../src/gone'
import { lockNow, lockState } from '../src/lock'
import { makeRouter } from '../src/router'
import { startSeenReporter } from '../src/sessions'
import { registerServiceWorker, registration, startSwBridge } from '../src/swBridge'
import { ui } from '../src/ui'
import type { Me } from '../src/windows/me'
import { closeRightPanel, rightPanelShown } from '../src/workspace/layout'
import { showRight } from '../src/workspace/rightView'
import {
  activeTab,
  moveTab,
  parts,
  startTabs,
  TABS_LAST_KEY,
  tabKey,
  tabs,
} from '../src/workspace/tabs'
import {
  answer,
  aSchedule,
  calls,
  DEVICE,
  error,
  lastSocket,
  open,
  router as appRouter,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

const identity = vi.hoisted(() => ({ me: null as { value: Me | null } | null }))
vi.mock('../src/windows/me', async (original) => {
  const { shallowRef } = await import('vue')
  identity.me = shallowRef<Me | null>(null)
  return { ...(await original<object>()), me: identity.me }
})

useFakeCore()

const OWN = { scriptURL: `${location.origin}/sw.js` }

type Listener = (e: unknown) => void

function fakeContainer(register: () => Promise<unknown>) {
  const listeners = new Set<Listener>()
  let started = false
  const queued: unknown[] = []
  const deliver = (e: unknown) => listeners.forEach((l) => l(e))
  return {
    register: vi.fn(register),
    addEventListener: vi.fn((type: string, l: Listener) => {
      if (type === 'message') listeners.add(l)
    }),
    removeEventListener: vi.fn((type: string, l: Listener) => {
      if (type === 'message') listeners.delete(l)
    }),
    // In browsers messages wait until this is called.
    startMessages: vi.fn(() => {
      started = true
      queued.splice(0).forEach(deliver)
    }),
    send(data: unknown, source: unknown = OWN) {
      const port = { postMessage: vi.fn() }
      const e = { data, source, ports: [port] }
      if (started) deliver(e)
      else queued.push(e)
      return port.postMessage
    },
  }
}

type Container = ReturnType<typeof fakeContainer>

function fakeRegistration(notices: Record<string, { close: () => void }[]> = {}) {
  return {
    getNotifications: vi.fn(async ({ tag }: { tag: string }) => notices[tag] ?? []),
  }
}

function install(container: Container | undefined) {
  if (container === undefined) {
    delete (navigator as { serviceWorker?: unknown }).serviceWorker
  } else {
    Object.defineProperty(navigator, 'serviceWorker', { value: container, configurable: true })
  }
}

let scope: EffectScope | null = null
const scoped = (fn: () => void) => {
  scope ??= effectScope()
  scope.run(fn)
}

beforeEach(() => {
  vi.stubGlobal('isSecureContext', true)
  install(undefined)
  registerServiceWorker()
})

afterEach(() => {
  scope?.stop()
  scope = null
  install(undefined)
  lockState.locked = false
  identity.me!.value = null
})

async function routerOn(path: string): Promise<Router> {
  const r = makeRouter(createMemoryHistory())
  await r.push(path)
  return r
}

describe('registering', () => {
  it('registers on a secure page', async () => {
    const reg = fakeRegistration()
    const sw = fakeContainer(async () => reg)
    install(sw)
    registerServiceWorker()
    expect(sw.register).toHaveBeenCalledExactlyOnceWith('/sw.js', { scope: '/' })
    expect(await registration()).toBe(reg)
  })

  it('quietly does without', async () => {
    vi.stubGlobal('isSecureContext', false)
    const sw = fakeContainer(async () => fakeRegistration())
    install(sw)
    registerServiceWorker()
    expect(sw.register).not.toHaveBeenCalled()
    expect(await registration()).toBe(null)

    vi.stubGlobal('isSecureContext', true)
    install(undefined)
    expect(() => registerServiceWorker()).not.toThrow()
    expect(await registration()).toBe(null)

    const failing = fakeContainer(async () => {
      throw new TypeError('Failed to register a ServiceWorker')
    })
    install(failing)
    registerServiceWorker()
    expect(failing.register).toHaveBeenCalledOnce()
    expect(await registration()).toBe(null)
    const r = await routerOn('/')
    expect(() => scoped(() => startSwBridge(r))).not.toThrow()
    await nextTick()
    expect(document.body.textContent).toBe('')
  })
})

describe('whether this tab views a conversation', () => {
  async function bridgeOn(path: string) {
    const sw = fakeContainer(async () => fakeRegistration())
    install(sw)
    registerServiceWorker()
    const r = await routerOn(path)
    scoped(() => {
      startTabs(r)
      startSeenReporter()
      startSwBridge(r)
    })
    return { sw, r }
  }

  it('answers whether it views the conversation', async () => {
    const { sw, r } = await bridgeOn('/sessions/S1')
    expect(sw.startMessages).toHaveBeenCalledOnce()
    expect(sw.send({ type: 'alweice-viewing?', session: 'S1' })).toHaveBeenCalledExactlyOnceWith({
      viewing: true,
    })
    await r.push('/sessions/S2')
    expect(sw.send({ type: 'alweice-viewing?', session: 'S1' })).toHaveBeenCalledExactlyOnceWith({
      viewing: false,
    })
    await r.push('/')
    expect(sw.send({ type: 'alweice-viewing?', session: 'S1' })).toHaveBeenCalledExactlyOnceWith({
      viewing: false,
    })
  })

  it('views the conversation of every part (PRD-42)', async () => {
    const { sw, r } = await bridgeOn('/sessions/S1')
    await r.push('/sessions/S2')
    await nextTick()
    const viewing = (session: string) =>
      sw.send({ type: 'alweice-viewing?', session }).mock.calls[0]![0].viewing as boolean
    expect(['S1', 'S2'].map(viewing)).toEqual([false, true])
    const s2 = tabs.value.find((t) => t.kind === 'session' && t.id === 'S2')!
    moveTab(tabKey(s2), { part: parts.value[0]!.id, side: 'right' })
    expect(['S1', 'S2', 'S3'].map(viewing)).toEqual([true, true, false])
    lockState.locked = true
    expect(['S1', 'S2'].map(viewing)).toEqual([false, false])
  })

  it('a locked tab is not viewing', async () => {
    const { sw } = await bridgeOn('/sessions/S1')
    lockState.locked = true
    expect(sw.send({ type: 'alweice-viewing?', session: 'S1' })).toHaveBeenCalledExactlyOnceWith({
      viewing: false,
    })
  })

  it('ignores messages not from its worker', async () => {
    const { sw, r } = await bridgeOn('/sessions/S1')
    const push = vi.spyOn(r, 'push')
    const strangers: unknown[] = [
      null,
      {},
      { scriptURL: `${location.origin}/other.js` },
      { scriptURL: 'https://elsewhere.example/sw.js' },
      { scriptURL: 'not a url' },
    ]
    for (const source of strangers) {
      expect(sw.send({ type: 'alweice-viewing?', session: 'S1' }, source)).not.toHaveBeenCalled()
      sw.send({ type: 'alweice-open', session: 'S2' }, source)
    }
    expect(sw.send({ type: 'viewing?', session: 'S1' })).not.toHaveBeenCalled()
    expect(sw.send({ type: 'alweice-viewing?', session: 5 })).not.toHaveBeenCalled()
    sw.send('alweice-open')
    await nextTick()
    expect(push).not.toHaveBeenCalled()
    expect(r.currentRoute.value.fullPath).toBe('/sessions/S1')
  })
})

describe('which conversations this window has (PRD-42)', () => {
  async function bridgeOn(path: string) {
    const sw = fakeContainer(async () => fakeRegistration())
    install(sw)
    registerServiceWorker()
    const r = await routerOn(path)
    scoped(() => {
      startTabs(r)
      startSwBridge(r)
    })
    const where = (session: unknown, machine: unknown = 'local', source: unknown = OWN) =>
      sw.send({ type: 'alweice-where?', session, machine }, source)
    const has = (session: string, machine?: string) =>
      where(session, machine).mock.calls[0]![0].has as boolean
    return { r, where, has }
  }

  it('has the tabs of every part, current or not', async () => {
    const { r, has } = await bridgeOn('/sessions/S1')
    await r.push('/sessions/S2')
    await r.push('/sessions/S3')
    await nextTick()
    const s3 = tabs.value.find((t) => t.kind === 'session' && t.id === 'S3')!
    moveTab(tabKey(s3), { part: parts.value[0]!.id, side: 'right' })
    expect(parts.value).toHaveLength(2)
    expect(['S1', 'S2', 'S3', 'S4', ''].map((id) => has(id))).toEqual([
      true,
      true,
      true,
      false,
      false,
    ])
  })

  it("another machine's conversation with the same id is not it", async () => {
    const { has } = await bridgeOn('/sessions/S1')
    expect(has('S1', 'a')).toBe(false)
    expect(has('S1')).toBe(true)
  })

  it('says which window it is', async () => {
    const { where } = await bridgeOn('/sessions/S1')
    const group = 'a'.repeat(32)
    for (const [me, main, inGroup] of [
      [{ group, id: 'main', main: true }, true, group],
      [{ group, id: 'b'.repeat(32), main: false }, false, group],
      [null, true, ''],
    ] as const) {
      identity.me!.value = me
      expect(where('S1')).toHaveBeenCalledExactlyOnceWith({ has: true, main, group: inGroup })
    }
  })

  it('answers when locked', async () => {
    const { where } = await bridgeOn('/sessions/S1')
    lockState.locked = true
    expect(where('S1')).toHaveBeenCalledExactlyOnceWith({ has: true, main: true, group: '' })
  })

  it('answers only its own worker, about a conversation', async () => {
    const { where } = await bridgeOn('/sessions/S1')
    for (const source of [null, {}, { scriptURL: 'https://elsewhere.example/sw.js' }]) {
      expect(where('S1', 'local', source)).not.toHaveBeenCalled()
    }
    for (const session of [5, null, undefined]) expect(where(session)).not.toHaveBeenCalled()
  })
})

describe('opening from a notice', () => {
  const hello = { machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } }
  const listed = (sessions: Session[]) => ({
    status: 200,
    body: { sessions, seq: 0, run: 'R' },
  })
  const gone = () => wrapper.find('[data-test=conversation-gone]')

  async function appOn(path: string, sessions: Session[]) {
    const sw = fakeContainer(async () => fakeRegistration())
    install(sw)
    registerServiceWorker()
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', listed(sessions))
    answer('GET /api/sessions/S1/items', 'pending')
    answer('GET /api/sessions/S2/items', 'pending')
    await open(path)
    scoped(() => startSwBridge(appRouter))
    await settle()
    return sw
  }

  it('opens the conversation', async () => {
    const sw = await appOn('/sessions/S1', [sessionOf('S1'), sessionOf('S2')])
    const push = vi.spyOn(appRouter, 'push')
    const replace = vi.spyOn(appRouter, 'replace')
    sw.send({ type: 'alweice-open', session: 'S2' })
    await settle()
    expect(push).toHaveBeenCalledExactlyOnceWith('/sessions/S2?from=notification')
    expect(replace).toHaveBeenCalledOnce()
    expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S2')
    expect(wrapper.find('[data-test=conversation]').exists()).toBe(true)
  })

  it('a gone conversation goes home with a note', async () => {
    await appOn('/sessions/GONE?from=notification', [sessionOf('S1')])
    expect(appRouter.currentRoute.value.fullPath).toBe('/')
    expect(gone().text()).toBe('That conversation no longer exists.')
    await appRouter.push('/sessions/S1')
    await settle()
    expect(gone().exists()).toBe(false)
  })

  it('a gone conversation goes back to the tab current before, with a note (PRD-37)', async () => {
    await appOn('/sessions/S1', [sessionOf('S1')])
    expect(tabs.value).toEqual([{ kind: 'session', machine: 'local', id: 'S1' }])
    const replace = vi.spyOn(appRouter, 'replace')
    await appRouter.push('/sessions/S9?from=notification')
    await settle()
    expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S1')
    expect(gone().text()).toBe('That conversation no longer exists.')
    expect(tabs.value).toEqual([{ kind: 'session', machine: 'local', id: 'S1' }])
    expect(replace).toHaveBeenCalledOnce()
  })

  it('a gone conversation goes home with a note, the bridge started before the app', async () => {
    const sw = fakeContainer(async () => fakeRegistration())
    install(sw)
    registerServiceWorker()
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', listed([sessionOf('S1')]))
    const r = await routerOn('/')
    scoped(() => startSwBridge(r))
    const app = mount(App, { global: { plugins: [r] }, attachTo: document.body })
    try {
      for (let i = 0; i < 5; i++) await flushPromises()
      sw.send({ type: 'alweice-open', session: 'GONE' })
      for (let i = 0; i < 5; i++) await flushPromises()
      expect(r.currentRoute.value.fullPath).toBe('/')
      expect(app.get('[data-test=conversation-gone]').text()).toBe(
        'That conversation no longer exists.',
      )
      await r.push('/sessions/S1')
      await r.push('/')
      await flushPromises()
      expect(app.find('[data-test=conversation-gone]').exists()).toBe(false)
    } finally {
      app.unmount()
    }
  })

  it('a conversation the tab has not heard of yet is read again, not gone', async () => {
    const sw = await appOn('/sessions/S1', [sessionOf('S1')])
    answer('GET /api/sessions', listed([sessionOf('S3'), sessionOf('S1')]))
    answer('GET /api/sessions/S3/items', 'pending')
    const reads = () => calls.filter((c) => c.method === 'GET' && c.path === '/api/sessions')
    const before = reads().length
    sw.send({ type: 'alweice-open', session: 'S3' })
    await settle()
    expect(reads().length).toBe(before + 1)
    expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S3')
    expect(gone().exists()).toBe(false)
  })

  it('waits for the list', async () => {
    const sw = fakeContainer(async () => fakeRegistration())
    install(sw)
    registerServiceWorker()
    let give!: (r: { status: number; body: unknown }) => void
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', { later: new Promise((resolve) => (give = resolve)) })
    answer('GET /api/sessions/S1/items', 'pending')
    await open('/sessions/S1?from=notification')
    scoped(() => startSwBridge(appRouter))
    await settle()
    expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S1?from=notification')
    give(listed([sessionOf('S1')]))
    await settle()
    expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S1')
  })

  it('locked: lands on it after unlocking', async () => {
    const sw = await appOn('/sessions/S1', [sessionOf('S1'), sessionOf('S2')])
    lastSocket().serverOpen()
    lastSocket().serverSend(hello)
    await settle()
    lockNow()
    await settle()
    sw.send({ type: 'alweice-open', session: 'S2' })
    await settle()
    expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S2?from=notification')
    expect(wrapper.find('[data-test=lock-screen]').exists()).toBe(true)

    answer('GET /api/sessions', listed([sessionOf('S1'), sessionOf('S2')]))
    answer('POST /api/unlock', { status: 204 })
    await wrapper.get('[data-test=lock-password]').setValue('pw')
    await wrapper.get('[data-test=lock-screen] form').trigger('submit')
    await settle()
    expect(lockState.locked).toBe(false)
    expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S2')
    expect(wrapper.find('[data-test=conversation]').exists()).toBe(true)
    expect(gone().exists()).toBe(false)
  })
})

describe('closing notices', () => {
  it('closes those of each conversation once it is shown, in any part (PRD-42)', async () => {
    const reg = fakeRegistration()
    install(fakeContainer(async () => reg))
    registerServiceWorker()
    const r = await routerOn('/sessions/S1')
    scoped(() => {
      startTabs(r)
      startSeenReporter()
      startSwBridge(r)
    })
    await r.push('/sessions/S2')
    await flushPromises()
    reg.getNotifications.mockClear()
    moveTab(tabKey(tabs.value[1]!), { part: parts.value[0]!.id, side: 'right' })
    await flushPromises()
    expect(reg.getNotifications.mock.calls).toEqual([[{ tag: 'session-S1' }]])
  })

  it('closes its notices when the conversation opens', async () => {
    const mine = [{ close: vi.fn() }, { close: vi.fn() }]
    const reg = fakeRegistration({ 'session-S1': mine })
    install(fakeContainer(async () => reg))
    registerServiceWorker()
    const r = await routerOn('/')
    scoped(() => {
      startTabs(r)
      startSeenReporter()
      startSwBridge(r)
    })
    await flushPromises()
    expect(reg.getNotifications).not.toHaveBeenCalled()

    await r.push('/sessions/S1')
    await vi.waitFor(() => expect(mine[1]!.close).toHaveBeenCalledOnce())
    expect(reg.getNotifications).toHaveBeenCalledExactlyOnceWith({ tag: 'session-S1' })
    expect(mine[0]!.close).toHaveBeenCalledOnce()

    await r.push('/')
    await flushPromises()
    expect(reg.getNotifications).toHaveBeenCalledOnce()
  })
})

describe("another machine's conversation (PRD-34)", () => {
  const box = (id: string, over: Partial<MachineView> = {}): MachineView => ({
    id,
    name: id === 'a' ? 'dev-box' : `box-${id}`,
    target: `wc@${id}`,
    os: 'linux',
    state: 'connected',
    reason: null,
    actions: [],
    warnings: [],
    compatible: true,
    remoteVersion: '0.8.0',
    remoteApi: 1,
    ...over,
  })
  const listed = (sessions: Session[], over: object = {}) => ({
    status: 200,
    body: { sessions, seq: 0, run: 'R', ...over },
  })
  const machinesAre = (...machines: MachineView[]) => ({
    status: 200,
    body: { machines, configHosts: [] },
  })
  const gone = () => wrapper.find('[data-test=conversation-gone]')
  const reads = (path: string) => calls.filter((c) => c.method === 'GET' && c.path === path)

  function machineAnswers(m: string, ...ids: string[]) {
    answer(`GET /api/machines/${m}/api/agents`, { status: 200, body: { agents: [] } })
    for (const id of ids) answer(`GET /api/machines/${m}/api/sessions/${id}/items`, 'pending')
  }

  async function appOn(path: string, reg = fakeRegistration()) {
    const sw = fakeContainer(async () => reg)
    install(sw)
    registerServiceWorker()
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', listed([sessionOf('S1')]))
    answer('GET /api/sessions/S1/items', 'pending')
    answer('GET /api/sessions/S9/items', 'pending')
    await open(path)
    scoped(() => startSwBridge(appRouter))
    await settle()
    return sw
  }

  describe('whether this tab views it', () => {
    async function bridgeOn(path: string) {
      const sw = fakeContainer(async () => fakeRegistration())
      install(sw)
      registerServiceWorker()
      const r = await routerOn(path)
      scoped(() => {
        startTabs(r)
        startSeenReporter()
        startSwBridge(r)
      })
      return { sw, r }
    }
    const asks = (sw: Container, machine: unknown, session = 'S1') => {
      const port = sw.send({ type: 'alweice-viewing?', session, machine })
      return port.mock.calls[0]![0]
    }

    it('compares the machine too', async () => {
      const { sw, r } = await bridgeOn('/m/a/sessions/S1')
      expect(asks(sw, 'a')).toEqual({ viewing: true })
      expect(asks(sw, 'local')).toEqual({ viewing: false })
      expect(asks(sw, 'b')).toEqual({ viewing: false })
      expect(asks(sw, undefined)).toEqual({ viewing: false })

      await r.push('/sessions/S1')
      expect(asks(sw, 'a')).toEqual({ viewing: false })
      expect(asks(sw, 'local')).toEqual({ viewing: true })
      expect(asks(sw, undefined)).toEqual({ viewing: true })
      expect(asks(sw, 5)).toEqual({ viewing: true })
    })

    it('goes to the machine a click says', async () => {
      const { sw, r } = await bridgeOn('/')
      const push = vi.spyOn(r, 'push').mockResolvedValue(undefined)
      sw.send({ type: 'alweice-open', session: 'S1', machine: 'a' })
      sw.send({ type: 'alweice-open', session: 'S1' })
      sw.send({ type: 'alweice-open', session: 'S/1', machine: 'a b' })
      expect(push.mock.calls.map(([to]) => to)).toEqual([
        '/m/a/sessions/S1?from=notification',
        '/sessions/S1?from=notification',
        '/m/a%20b/sessions/S%2F1?from=notification',
      ])
    })
  })

  describe('opening from a notice', () => {
    it('opens it', async () => {
      answer('GET /api/machines', machinesAre(box('a')))
      answer('GET /api/machines/a/api/sessions', listed([sessionOf('S1')]))
      machineAnswers('a', 'S1')
      const sw = await appOn('/sessions/S1')
      sw.send({ type: 'alweice-open', session: 'S1', machine: 'a' })
      await settle()
      expect(appRouter.currentRoute.value.fullPath).toBe('/m/a/sessions/S1')
      expect(gone().exists()).toBe(false)
    })

    it('waits for the machines', async () => {
      let give!: (r: { status: number; body: unknown }) => void
      answer('GET /api/machines', { later: new Promise((resolve) => (give = resolve)) })
      answer('GET /api/machines/a/api/sessions', listed([sessionOf('S1')]))
      machineAnswers('a', 'S1')
      await appOn('/m/a/sessions/S1?from=notification')
      expect(appRouter.currentRoute.value.fullPath).toBe('/m/a/sessions/S1?from=notification')
      expect(gone().exists()).toBe(false)
      give(machinesAre(box('a')))
      await settle()
      expect(appRouter.currentRoute.value.fullPath).toBe('/m/a/sessions/S1')
      expect(gone().exists()).toBe(false)
    })

    it("this machine's does not wait for the machines", async () => {
      answer('GET /api/machines', 'pending')
      await appOn('/sessions/S1?from=notification')
      expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S1')
    })

    it("this machine's is settled when the machines can't be read", async () => {
      answer('GET /api/machines', { status: 500 })
      await appOn('/sessions/S1?from=notification')
      expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S1')
      const before = reads('/api/sessions').length
      await appRouter.push('/sessions/S9?from=notification')
      await settle()
      expect(reads('/api/sessions').length).toBe(before + 1)
      expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S1')
      expect(goneNoticeAt.value).toBe('/sessions/S1')
    })

    it("this machine's is settled when the core can't read the machines", async () => {
      answer('GET /api/machines', error(503, 'MACHINES_UNAVAILABLE', 'broken'))
      await appOn('/sessions/S1?from=notification')
      expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S1')
      const before = reads('/api/sessions').length
      await appRouter.push('/sessions/S9?from=notification')
      await settle()
      expect(reads('/api/sessions').length).toBe(before + 1)
      expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S1')
      expect(gone().text()).toBe('That conversation no longer exists.')
    })

    it('a machine no longer there is gone, without waiting for its list', async () => {
      answer('GET /api/machines', machinesAre())
      await appOn('/m/a/sessions/S1?from=notification')
      expect(appRouter.currentRoute.value.fullPath).toBe('/')
      expect(gone().text()).toBe('That conversation no longer exists.')
      expect(reads('/api/machines/a/api/sessions')).toHaveLength(0)
    })

    it('a machine removed while its list is missing is gone', async () => {
      answer('GET /api/machines', machinesAre(box('a')))
      answer('GET /api/machines/a/api/sessions', error(500, 'INTERNAL', 'broken'))
      machineAnswers('a', 'S1')
      await appOn('/m/a/sessions/S1?from=notification')
      expect(appRouter.currentRoute.value.fullPath).toBe('/m/a/sessions/S1?from=notification')
      lastSocket().serverOpen()
      lastSocket().serverSend({
        machine: 'local',
        seq: 0,
        type: 'hello',
        session: null,
        data: { run: 'R', machines: { a: '' } },
      })
      lastSocket().serverSend({
        machine: 'local',
        seq: 1,
        type: 'machine.removed',
        session: null,
        data: { id: 'a' },
      })
      await settle()
      expect(appRouter.currentRoute.value.fullPath).toBe('/')
      expect(gone().text()).toBe('That conversation no longer exists.')
    })

    it("a conversation not on that machine's list is read again there", async () => {
      answer('GET /api/machines', machinesAre(box('a')))
      answer(
        'GET /api/machines/a/api/sessions',
        listed([sessionOf('S2')]),
        listed([sessionOf('S2')]),
        listed([sessionOf('S3'), sessionOf('S2')]),
      )
      machineAnswers('a', 'S1', 'S2', 'S3')
      const sw = await appOn('/sessions/S1')
      const local = reads('/api/sessions').length
      const before = reads('/api/machines/a/api/sessions').length

      sw.send({ type: 'alweice-open', session: 'S1', machine: 'a' })
      await settle()
      expect(reads('/api/machines/a/api/sessions').length).toBe(before + 1)
      expect(reads('/api/sessions').length).toBe(local)
      expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S1')
      expect(gone().text()).toBe('That conversation no longer exists.')

      sw.send({ type: 'alweice-open', session: 'S3', machine: 'a' })
      await settle()
      expect(reads('/api/machines/a/api/sessions').length).toBe(before + 2)
      expect(reads('/api/sessions').length).toBe(local)
      expect(appRouter.currentRoute.value.fullPath).toBe('/m/a/sessions/S3')
      expect(gone().exists()).toBe(false)
    })

    it("a conversation read again there opens on the right of the tab before (PRD-37)", async () => {
      answer('GET /api/machines', machinesAre(box('a')))
      answer(
        'GET /api/machines/a/api/sessions',
        listed([sessionOf('S2')]),
        listed([sessionOf('S2')]),
        listed([sessionOf('S3'), sessionOf('S2')]),
      )
      machineAnswers('a', 'S1', 'S2', 'S3')
      const sw = await appOn('/sessions/S1')
      const local = { kind: 'session', machine: 'local', id: 'S1' }

      sw.send({ type: 'alweice-open', session: 'S1', machine: 'a' })
      await settle()
      expect(appRouter.currentRoute.value.fullPath).toBe('/sessions/S1')
      expect(tabs.value).toEqual([local])

      sw.send({ type: 'alweice-open', session: 'S3', machine: 'a' })
      await settle()
      expect(appRouter.currentRoute.value.fullPath).toBe('/m/a/sessions/S3')
      const s3 = { kind: 'session', machine: 'a', id: 'S3' }
      expect(tabs.value).toEqual([local, s3])
      expect(activeTab.value).toEqual(s3)
    })

    it('an offline or incompatible machine shows the conversation kept', async () => {
      answer(
        'GET /api/machines',
        machinesAre(box('a', { state: 'offline' }), box('b', { compatible: false })),
      )
      answer('GET /api/machines/a/api/sessions', listed([sessionOf('S1')], { offline: true }))
      answer('GET /api/machines/b/api/sessions', listed([sessionOf('S9')], { incompatible: true }))
      answer('GET /api/machines/a/api/agents', error(503, 'MACHINE_OFFLINE', 'offline'))
      answer('GET /api/machines/b/api/agents', error(409, 'MACHINE_INCOMPATIBLE', 'incompatible'))
      await appOn('/m/a/sessions/S1?from=notification')
      expect(appRouter.currentRoute.value.fullPath).toBe('/m/a/sessions/S1')
      await appRouter.push('/m/b/sessions/S9?from=notification')
      await settle()
      expect(appRouter.currentRoute.value.fullPath).toBe('/m/b/sessions/S9')
      expect(gone().exists()).toBe(false)
    })

    it('locked: lands on it after unlocking', async () => {
      answer('GET /api/machines', machinesAre(box('a')))
      answer('GET /api/machines/a/api/sessions', listed([sessionOf('S1')]))
      machineAnswers('a', 'S1')
      const sw = await appOn('/sessions/S1')
      lastSocket().serverOpen()
      lastSocket().serverSend({
        machine: 'local',
        seq: 0,
        type: 'hello',
        session: null,
        data: { run: 'R', machines: { a: 'R' } },
      })
      await settle()
      lockNow()
      await settle()
      sw.send({ type: 'alweice-open', session: 'S1', machine: 'a' })
      await settle()
      expect(appRouter.currentRoute.value.fullPath).toBe('/m/a/sessions/S1?from=notification')
      expect(wrapper.find('[data-test=lock-screen]').exists()).toBe(true)

      answer('POST /api/unlock', { status: 204 })
      await wrapper.get('[data-test=lock-password]').setValue('pw')
      await wrapper.get('[data-test=lock-screen] form').trigger('submit')
      await settle()
      expect(lockState.locked).toBe(false)
      expect(appRouter.currentRoute.value.fullPath).toBe('/m/a/sessions/S1')
      expect(gone().exists()).toBe(false)
    })
  })

  it("closes that machine's notices when its conversation opens", async () => {
    const theirs = [{ close: vi.fn() }]
    const mine = [{ close: vi.fn() }]
    const reg = fakeRegistration({ 'session-a:S1': theirs, 'session-S1': mine })
    install(fakeContainer(async () => reg))
    registerServiceWorker()
    const r = await routerOn('/')
    scoped(() => {
      startTabs(r)
      startSeenReporter()
      startSwBridge(r)
    })
    await r.push('/m/a/sessions/S1')
    await vi.waitFor(() => expect(theirs[0]!.close).toHaveBeenCalledOnce())
    expect(reg.getNotifications).toHaveBeenCalledExactlyOnceWith({ tag: 'session-a:S1' })
    expect(mine[0]!.close).not.toHaveBeenCalled()

    await r.push('/sessions/S1')
    await vi.waitFor(() => expect(mine[0]!.close).toHaveBeenCalledOnce())
    expect(reg.getNotifications).toHaveBeenLastCalledWith({ tag: 'session-S1' })
    expect(theirs[0]!.close).toHaveBeenCalledOnce()
  })
})

describe('the transfers list (PRD-39)', () => {
  async function bridge() {
    const sw = fakeContainer(async () => fakeRegistration())
    install(sw)
    registerServiceWorker()
    const r = await routerOn('/')
    scoped(() => startSwBridge(r))
    return { sw, r }
  }
  const setVisibility = (value: DocumentVisibilityState) =>
    Object.defineProperty(document, 'visibilityState', { value, configurable: true })

  beforeEach(() => closeRightPanel())
  afterEach(() => {
    transfersView.open = false
    closeRightPanel()
    setVisibility('visible')
  })

  it('a clicked transfer notice opens the panel on the list', async () => {
    const { sw } = await bridge()
    expect(rightPanelShown.value).toBe(false)
    sw.send({ type: 'alweice-open-transfers' })
    expect(rightPanelShown.value).toBe(true)
    expect(transfersView.open).toBe(true)
  })

  it('answers whether it shows the list', async () => {
    const { sw } = await bridge()
    const ask = () => sw.send({ type: 'alweice-viewing-transfers?' })
    expect(ask()).toHaveBeenCalledExactlyOnceWith({ viewing: false })
    sw.send({ type: 'alweice-open-transfers' })
    expect(ask()).toHaveBeenCalledExactlyOnceWith({ viewing: true })

    setVisibility('hidden')
    expect(ask()).toHaveBeenCalledExactlyOnceWith({ viewing: false })
    setVisibility('visible')

    lockState.locked = true
    expect(ask()).toHaveBeenCalledExactlyOnceWith({ viewing: false })
    lockState.locked = false

    closeRightPanel()
    expect(ask()).toHaveBeenCalledExactlyOnceWith({ viewing: false })
    sw.send({ type: 'alweice-open-transfers' })

    transfersView.open = false
    expect(ask()).toHaveBeenCalledExactlyOnceWith({ viewing: false })
  })

  it('does not show the list while the side panel stops at another view', async () => {
    const { sw } = await bridge()
    const ask = () => sw.send({ type: 'alweice-viewing-transfers?' })
    sw.send({ type: 'alweice-open-transfers' })
    showRight('git')
    expect(rightPanelShown.value).toBe(true)
    expect(transfersView.open).toBe(true)
    expect(ask()).toHaveBeenCalledExactlyOnceWith({ viewing: false })
    sw.send({ type: 'alweice-open-transfers' })
    expect(ask()).toHaveBeenCalledExactlyOnceWith({ viewing: true })
  })

  it('ignores them from anyone else; the conversation messages work as before', async () => {
    const sw = fakeContainer(async () => fakeRegistration())
    install(sw)
    registerServiceWorker()
    const r = await routerOn('/sessions/S1')
    scoped(() => {
      startTabs(r)
      startSeenReporter()
      startSwBridge(r)
    })
    const stranger = { scriptURL: 'https://elsewhere.example/sw.js' }
    sw.send({ type: 'alweice-open-transfers' }, stranger)
    expect(transfersView.open).toBe(false)
    expect(rightPanelShown.value).toBe(false)
    sw.send({ type: 'alweice-open-transfers' })
    expect(sw.send({ type: 'alweice-viewing-transfers?' }, stranger)).not.toHaveBeenCalled()

    expect(sw.send({ type: 'alweice-viewing?', session: 'S1' })).toHaveBeenCalledExactlyOnceWith({
      viewing: true,
    })
    const push = vi.spyOn(r, 'push')
    sw.send({ type: 'alweice-open', session: 'S2' })
    expect(push).toHaveBeenCalledExactlyOnceWith('/sessions/S2?from=notification')
  })
})

describe('the plugins of a machine (PRD-67)', () => {
  let app: ReturnType<typeof mount> | null = null
  let r: Router

  const box: MachineView = {
    id: 'm1',
    name: 'dev-box',
    target: 'wc@dev-box',
    os: 'linux',
    state: 'offline',
    reason: null,
    actions: [],
    warnings: [],
    compatible: true,
    remoteVersion: '0.18.0',
    remoteApi: 1,
  }

  beforeEach(() => {
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/machines', { status: 200, body: { machines: [box], configHosts: [] } })
    answer('GET /api/machines/m1/api/sessions', {
      status: 200,
      body: { sessions: [], seq: 0, run: 'R', offline: true },
    })
    answer('GET /api/machines/m1/api/agents', error(503, 'MACHINE_OFFLINE', 'offline'))
    answer('GET /api/plugins/hub', {
      status: 200,
      body: { git: true, agents: [], marketplaces: [], plugins: [], jobs: [], checks: [] },
    })
    answer('GET /api/plugins/jobs', { status: 200, body: { jobs: [], checks: [] } })
  })
  afterEach(() => {
    app?.unmount()
    app = null
  })

  const settled = async () => {
    for (let i = 0; i < 10; i++) await flushPromises()
  }
  async function load(path: string) {
    const sw = fakeContainer(async () => fakeRegistration())
    install(sw)
    registerServiceWorker()
    const history = createMemoryHistory()
    history.replace(path)
    r = makeRouter(history)
    scoped(() => startSwBridge(r))
    app = mount(App, { global: { plugins: [r] }, attachTo: document.body })
    await settled()
    return sw
  }
  const address = () => r.currentRoute.value.fullPath
  const find = (test: string) => app!.find(`[data-test=${test}]`)
  function pluginsOn(): string | null {
    const heading = find('settings-heading')
    if (!heading.exists() || heading.text() !== 'Plugins') return null
    return app!.get('#plugins-machine').text().includes('dev-box') ? 'dev-box' : 'this computer'
  }
  async function unlock() {
    answer('POST /api/unlock', { status: 204 })
    await find('lock-password').setValue('pw')
    await app!.get('[data-test=lock-screen] form').trigger('submit')
    await settled()
    expect(lockState.locked).toBe(false)
  }

  it('a clicked notice opens those of its machine', async () => {
    const sw = await load('/')
    sw.send({ type: 'alweice-open-plugins', machine: 'm1' })
    await settled()
    expect(pluginsOn()).toBe('dev-box')
    expect(find('plugins-notice').text()).toBe('dev-box is offline. Reconnect it in Machines.')
    sw.send({ type: 'alweice-open-plugins', machine: 'local' })
    await settled()
    expect(pluginsOn()).toBe('this computer')
    sw.send({ type: 'alweice-open-plugins', machine: 'm1' })
    sw.send({ type: 'alweice-open-plugins', machine: 7 })
    await settled()
    expect(pluginsOn()).toBe('this computer')
    expect(address()).toBe('/')
  })

  it('ignores anyone but its own worker', async () => {
    const sw = await load('/')
    for (const source of [null, {}, { scriptURL: 'https://elsewhere.example/sw.js' }]) {
      sw.send({ type: 'alweice-open-plugins', machine: 'm1' }, source)
    }
    await settled()
    expect(ui.dialog).toBe('none')
    expect(pluginsOn()).toBe(null)
  })

  it.each([
    ['local', 'this computer'],
    ['m1', 'dev-box'],
  ])('an address with `?plugins=%s` opens them, and only that goes', async (machine, on) => {
    await load(`/?plugins=${machine}&x=1#h`)
    expect(pluginsOn()).toBe(on)
    expect(address()).toBe('/?x=1#h')
  })

  it.each(['/?plugins', '/?plugins=', '/?plugins=m1&plugins=m1'])(
    'an address that names no one machine opens those of this one: %s',
    async (path) => {
      await load(path)
      expect(pluginsOn()).toBe('this computer')
      expect(address()).toBe('/')
    },
  )

  it('opens them over the tab a new window goes back to', async () => {
    answer('GET /api/sessions', {
      status: 200,
      body: { sessions: [sessionOf('S1')], seq: 0, run: 'R' },
    })
    answer('GET /api/sessions/S1/items', 'pending')
    const s1 = { kind: 'session', machine: 'local', id: 'S1' } as const
    localStorage.setItem(TABS_LAST_KEY, JSON.stringify({ tabs: [s1], active: tabKey(s1) }))
    await load('/?plugins=m1')
    expect(pluginsOn()).toBe('dev-box')
    expect(tabs.value).toEqual([s1])
    expect(address()).toBe('/sessions/S1')
  })

  it('locked, a clicked notice: they are there after unlocking', async () => {
    const sw = await load('/')
    lockNow()
    await settled()
    sw.send({ type: 'alweice-open-plugins', machine: 'm1' })
    await settled()
    expect(find('lock-screen').exists()).toBe(true)
    expect(pluginsOn()).toBe(null)
    await unlock()
    expect(pluginsOn()).toBe('dev-box')
  })

  it('locked, the address: they are there after unlocking', async () => {
    const locked = state(true, true, undefined, { locked: true })
    answer('GET /api/auth/state', locked, state(true, true))
    await load('/?plugins=m1')
    expect(find('lock-screen').exists()).toBe(true)
    expect(pluginsOn()).toBe(null)
    await unlock()
    expect(pluginsOn()).toBe('dev-box')
    expect(address()).toBe('/')
  })

  async function signIn() {
    expect(address()).toBe('/login')
    answer('POST /api/auth/login', { status: 204 })
    const device = { ...DEVICE, passkey: true }
    answer('GET /api/auth/state', state(true, true, undefined, { device }))
    await app!.get('input[type=password]').setValue('pw')
    await app!.get('form').trigger('submit')
    await settled()
    expect(address()).toBe('/')
    expect(find('sidebar').exists()).toBe(true)
  }

  it('signed out, the address: nothing opens by itself after signing in', async () => {
    answer('GET /api/auth/state', state(true, false))
    await load('/?plugins=m1')
    await signIn()
    expect(ui.dialog).toBe('none')
    expect(pluginsOn()).toBe(null)
  })

  it('signed out, a clicked notice: nothing opens by itself after signing in', async () => {
    answer('GET /api/auth/state', state(true, false))
    const sw = await load('/')
    sw.send({ type: 'alweice-open-plugins', machine: 'm1' })
    await signIn()
    expect(ui.dialog).toBe('none')
    expect(pluginsOn()).toBe(null)
  })

  it('a machine no longer there: those of this one', async () => {
    const sw = await load('/?plugins=gone')
    expect(pluginsOn()).toBe('this computer')
    expect(address()).toBe('/')
    sw.send({ type: 'alweice-open-plugins', machine: 'm1' })
    await settled()
    expect(pluginsOn()).toBe('dev-box')
    sw.send({ type: 'alweice-open-plugins', machine: 'gone' })
    await settled()
    expect(pluginsOn()).toBe('this computer')
  })
})

describe('a schedule from a notice', () => {
  let app: ReturnType<typeof mount> | null = null
  let r: Router

  const listOf = (...ids: string[]) => ({
    status: 200,
    body: { schedules: ids.map((id) => aSchedule(id)), seq: 0 },
  })

  beforeEach(() => {
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/schedules', listOf('A', 'B'))
  })
  afterEach(() => {
    app?.unmount()
    app = null
    ui.dialog = 'none'
  })

  const settled = async () => {
    for (let i = 0; i < 10; i++) await flushPromises()
  }
  async function load(path: string) {
    const sw = fakeContainer(async () => fakeRegistration())
    install(sw)
    registerServiceWorker()
    const history = createMemoryHistory()
    history.replace(path)
    r = makeRouter(history)
    scoped(() => startSwBridge(r))
    app = mount(App, { global: { plugins: [r] }, attachTo: document.body })
    await settled()
    return sw
  }
  const title = () => {
    const dialog = app!.find('[data-test=schedule-dialog]')
    return dialog.exists() ? dialog.get('h2').text() : null
  }
  const click = (sw: Container, schedule: unknown) =>
    sw.send({ type: 'alweice-open-schedule', schedule })
  async function unlock() {
    answer('POST /api/unlock', { status: 204 })
    await app!.get('[data-test=lock-password]').setValue('pw')
    await app!.get('[data-test=lock-screen] form').trigger('submit')
    await settled()
  }

  it('opens, and its group unfolds', async () => {
    const sw = await load('/')
    expect(app!.find('[data-test=schedule]').exists()).toBe(false)
    click(sw, 'A')
    await settled()
    expect(title()).toBe('Schedule A')
    expect(app!.findAll('[data-test=schedule]')).toHaveLength(2)
  })

  it('opens from an address, and only that goes', async () => {
    await load('/?schedule=B&x=1#h')
    expect(title()).toBe('Schedule B')
    expect(r.currentRoute.value.fullPath).toBe('/?x=1#h')
  })

  it.each(['/?schedule=GONE', '/?schedule', '/?schedule=A&schedule=B'])(
    'opens nothing for %s',
    async (path) => {
      await load(path)
      expect(ui.dialog).toBe('none')
      expect(r.currentRoute.value.fullPath).toBe('/')
    },
  )

  it('opens one it has not heard of yet', async () => {
    const sw = await load('/')
    answer('GET /api/schedules', listOf('A', 'B', 'C'))
    click(sw, 'C')
    await settled()
    expect(title()).toBe('Schedule C')
  })

  it.each([
    ['another read takes over', 'resync', 'pending' as const],
    ['that read fails', 'schedule.changed', error(500, 'INTERNAL', 'Broken.')],
  ])('opens one it has not heard of yet, also when %s', async (_, type, first) => {
    const sw = await load('/')
    answer('GET /api/schedules', first, listOf('A', 'B', 'C'))
    click(sw, 'C')
    await settled()
    expect(ui.dialog).toBe('none')
    lastSocket().serverSend({
      machine: 'local',
      seq: 1,
      type,
      session: null,
      data: aSchedule('A'),
    })
    await settled()
    expect(title()).toBe('Schedule C')
  })

  it('looks again at a second click, when it could not at the first', async () => {
    const sw = await load('/')
    answer('GET /api/schedules', error(500, 'INTERNAL', 'Broken.'), listOf('A', 'B', 'C'))
    click(sw, 'C')
    await settled()
    expect(ui.dialog).toBe('none')
    click(sw, 'C')
    await settled()
    expect(title()).toBe('Schedule C')
  })

  it('waits until the page is unlocked', async () => {
    const sw = await load('/')
    lockNow()
    await settled()
    click(sw, 'A')
    await settled()
    expect(ui.dialog).toBe('none')
    await unlock()
    expect(title()).toBe('Schedule A')
  })

  it('is left to the main window', async () => {
    const sw = await load('/')
    identity.me!.value = { group: 'g', id: 'w', main: false }
    click(sw, 'A')
    await settled()
    identity.me!.value = { group: 'g', id: 'main', main: true }
    await settled()
    expect(ui.dialog).toBe('none')
    click(sw, 'B')
    await settled()
    expect(title()).toBe('Schedule B')
  })

  it('ignores a message that is not as agreed', async () => {
    const sw = await load('/')
    click(sw, 7)
    sw.send({ type: 'alweice-open-schedule', schedule: 'A' }, null)
    await settled()
    expect(ui.dialog).toBe('none')
  })
})
