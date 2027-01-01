import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  VIEWING_TIMEOUT_MS,
  onActivate,
  onInstall,
  onNotificationClick,
  onPush,
  onSubscriptionChange,
  type Channel,
  type ClickEventLike,
  type ExtendableEventLike,
  type NoticeOptions,
  type PushEventLike,
  type SubscriptionChangeEventLike,
  type SwScope,
  type SwWindow,
} from '../src/sw/handlers'
import { fromBase64url } from '../src/base64url'

type FakePort = { reply(data: unknown): void }

function tab(
  visibilityState: DocumentVisibilityState,
  answer: ((session: string, machine: string) => unknown) | 'silent' = 'silent',
  transfers: (() => unknown) | 'silent' = 'silent',
  where: ((session: string, machine: string) => unknown) | 'silent' = 'silent',
) {
  return {
    visibilityState,
    postMessage: vi.fn((message: unknown, transfer?: unknown[]) => {
      const m = message as { type: string; session: string; machine: string }
      const port = transfer?.[0] as FakePort | undefined
      if (m.type === 'alweice-viewing?' && answer !== 'silent') {
        port!.reply(answer(m.session, m.machine))
      } else if (m.type === 'alweice-viewing-transfers?' && transfers !== 'silent') {
        port!.reply(transfers())
      } else if (m.type === 'alweice-where?' && where !== 'silent') {
        port!.reply(where(m.session, m.machine))
      }
    }),
    focus: vi.fn(async () => {}),
  } satisfies SwWindow
}

const windowOf = (group: string, main: boolean, has = false) =>
  tab('visible', 'silent', 'silent', () => ({ has, main, group }))

const sent = (t: ReturnType<typeof tab>) =>
  t.postMessage.mock.calls
    .map(([message]) => message as { type: string })
    .filter((m) => m.type !== 'alweice-where?')

const SUBSCRIBED = { endpoint: 'https://push.example/mine', keys: { p256dh: 'P2', auth: 'A2' } }

function scopeWith(tabs: SwWindow[]) {
  const claimed = Promise.resolve()
  return {
    clients: {
      matchAll: vi.fn(async () => tabs),
      openWindow: vi.fn(async () => null),
      claim: vi.fn(() => claimed),
    },
    registration: {
      showNotification: vi.fn(async (_title: string, _options: NoticeOptions) => {}),
      pushManager: {
        subscribe: vi.fn(async (_options: unknown) => ({ toJSON: () => SUBSCRIBED })),
      },
    },
    skipWaiting: vi.fn(async () => {}),
    fetch: vi.fn(async (_input: string, _init?: RequestInit): Promise<Response> => {
      throw new Error('no answer')
    }),
    addEventListener: vi.fn(),
  }
}

function fakeChannel(): Channel {
  const port1: Channel['port1'] = { onmessage: null, close: vi.fn() }
  const port2: FakePort = {
    reply(data) {
      port1.onmessage?.({ data } as MessageEvent)
    },
  }
  return { port1, port2: port2 as unknown as Transferable }
}

async function push(scope: ReturnType<typeof scopeWith>, content: unknown) {
  let done: Promise<unknown> | null = null
  const event: PushEventLike = {
    data:
      content === undefined
        ? null
        : {
            json: () => {
              if (typeof content === 'string') return JSON.parse(content)
              return content
            },
          },
    waitUntil: (p) => {
      done = p
    },
  }
  onPush(scope as unknown as SwScope, event, fakeChannel)
  if (done === null) throw new Error('waitUntil was not called')
  return done
}

function startClick(scope: ReturnType<typeof scopeWith>, data: unknown) {
  let done: Promise<unknown> | null = null
  const close = vi.fn()
  const event: ClickEventLike = {
    notification: { data, close },
    waitUntil: (p) => {
      done = p
    },
  }
  onNotificationClick(scope as unknown as SwScope, event, fakeChannel)
  if (done === null) throw new Error('waitUntil was not called')
  return { close, done: done as Promise<unknown> }
}

async function click(scope: ReturnType<typeof scopeWith>, data: unknown) {
  vi.useFakeTimers()
  const { close, done } = startClick(scope, data)
  await vi.advanceTimersByTimeAsync(VIEWING_TIMEOUT_MS)
  await done
  return close
}

const ICONS = { icon: '/icons/icon-192.png', badge: '/icons/badge-96.png' }
const done = { v: 1, kind: 'done', session: 'S1', title: 'Fix login bug' }

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('the service worker', () => {
  it('listens to these events only', async () => {
    const scope = scopeWith([])
    vi.stubGlobal('self', scope)
    vi.resetModules()
    await import('../src/sw/sw')
    const events = scope.addEventListener.mock.calls.map(([type]) => type)
    expect(events.sort()).toEqual([
      'activate',
      'install',
      'notificationclick',
      'push',
      'pushsubscriptionchange',
    ])
    expect(events).not.toContain('fetch')
    expect(events).not.toContain('message')
  })

  it('takes over at once', () => {
    const scope = scopeWith([])
    onInstall(scope as unknown as SwScope)
    expect(scope.skipWaiting).toHaveBeenCalledOnce()
    const waited: Promise<unknown>[] = []
    const event: ExtendableEventLike = { waitUntil: (p) => waited.push(p) }
    onActivate(scope as unknown as SwScope, event)
    expect(scope.clients.claim).toHaveBeenCalledOnce()
    expect(waited).toEqual([scope.clients.claim.mock.results[0]!.value])
    expect(waited[0]).toBe(scope.clients.claim.mock.results[0]!.value)
  })
})

describe('a push', () => {
  it('shows a done notice', async () => {
    const scope = scopeWith([])
    await push(scope, done)
    expect(scope.registration.showNotification).toHaveBeenCalledOnce()
    expect(scope.registration.showNotification).toHaveBeenCalledWith('Fix login bug', {
      body: 'Done',
      ...ICONS,
      tag: 'session-S1',
      renotify: true,
      data: { session: 'S1', machine: null },
    })
  })

  it('shows each kind', async () => {
    for (const [kind, body] of [
      ['needs_you', 'Needs you'],
      ['failed', 'Failed'],
    ]) {
      const scope = scopeWith([])
      await push(scope, { ...done, kind })
      expect(scope.registration.showNotification).toHaveBeenCalledWith('Fix login bug', {
        body,
        ...ICONS,
        tag: 'session-S1',
        renotify: true,
        data: { session: 'S1', machine: null },
      })
    }
  })

  it('says when a usage limit stopped it', async () => {
    const machine = { id: 'a', name: 'dev-box' }
    const failed = { ...done, kind: 'failed' }
    for (const [push_, body] of [
      [{ ...failed, reason: 'quota' }, 'Failed · usage limit'],
      [{ ...failed, reason: 'quota', machine }, 'Failed · usage limit · dev-box'],
      [{ ...failed, reason: 'weather' }, 'Failed'],
      [{ ...failed, reason: 7, machine }, 'Failed · dev-box'],
      [{ ...done, reason: 'quota' }, 'Done'],
    ] as const) {
      const scope = scopeWith([])
      await push(scope, push_)
      expect(scope.registration.showNotification.mock.calls[0]![1].body).toBe(body)
    }
  })

  it('an untitled conversation', async () => {
    const scope = scopeWith([])
    await push(scope, { ...done, title: '' })
    expect(scope.registration.showNotification.mock.calls[0]![0]).toBe('New conversation')
  })

  it('shows the test notice', async () => {
    const viewer = tab('visible', () => ({ viewing: true }))
    const scope = scopeWith([viewer])
    await push(scope, { v: 1, kind: 'test', session: null, title: '' })
    expect(scope.registration.showNotification).toHaveBeenCalledWith('Alweice Hub', {
      body: 'Notifications are on for this device.',
      ...ICONS,
      tag: 'alweice-test',
      data: { session: null, machine: null },
    })
    expect(scope.clients.matchAll).not.toHaveBeenCalled()
    expect(viewer.postMessage).not.toHaveBeenCalled()
  })

  it("shows something for what it can't read", async () => {
    const unreadable: unknown[] = [
      { ...done, v: 2 },
      { v: 1, session: 'S1', title: 'Fix login bug' },
      { ...done, kind: 'exploded' },
      { ...done, kind: 'toString' },
      { ...done, session: null },
      { ...done, title: 7 },
      'not json {',
      undefined,
      null,
      'just text',
    ]
    for (const content of unreadable) {
      const viewer = tab('visible', () => ({ viewing: true }))
      const scope = scopeWith([viewer])
      await push(scope, content)
      expect(scope.registration.showNotification, JSON.stringify(content)).toHaveBeenCalledWith(
        'Alweice Hub',
        {
          body: 'Something changed in Alweice Hub.',
          ...ICONS,
          tag: 'alweice-other',
          data: { session: null, machine: null },
        },
      )
      expect(scope.clients.matchAll).not.toHaveBeenCalled()
    }
  })

  it('a tab viewing it stops the notice', async () => {
    const other = tab('visible', () => ({ viewing: false }))
    const viewer = tab('visible', (session) => ({ viewing: session === 'S1' }))
    const scope = scopeWith([other, viewer])
    await push(scope, done)
    expect(other.postMessage).toHaveBeenCalledOnce()
    expect(viewer.postMessage).toHaveBeenCalledOnce()
    expect(scope.registration.showNotification).not.toHaveBeenCalled()
  })

  it('hidden tabs are not asked', async () => {
    const shown = tab('visible', () => ({ viewing: false }))
    const hidden = tab('hidden', () => ({ viewing: true }))
    const scope = scopeWith([shown, hidden])
    await push(scope, done)
    expect(hidden.postMessage).not.toHaveBeenCalled()
    expect(scope.registration.showNotification).toHaveBeenCalledOnce()
  })

  it('a silent tab counts as not viewing', async () => {
    vi.useFakeTimers()
    const silent = tab('visible', 'silent')
    const slow = tab('visible', 'silent')
    const scope = scopeWith([silent, slow])
    const handled = push(scope, done)
    await vi.advanceTimersByTimeAsync(0)
    expect(silent.postMessage).toHaveBeenCalledOnce()
    expect(slow.postMessage).toHaveBeenCalledOnce()
    await vi.advanceTimersByTimeAsync(VIEWING_TIMEOUT_MS - 1)
    expect(scope.registration.showNotification).not.toHaveBeenCalled()
    await vi.advanceTimersByTimeAsync(1)
    await handled
    expect(VIEWING_TIMEOUT_MS).toBe(300)
    expect(scope.registration.showNotification).toHaveBeenCalledOnce()
  })

  it('an answer that is not a yes counts as no', async () => {
    const odd = tab('visible', () => 'yes')
    const scope = scopeWith([odd])
    await push(scope, done)
    expect(scope.registration.showNotification).toHaveBeenCalledOnce()
  })

  it('asks uncontrolled tabs too', async () => {
    const shown = tab('visible', () => ({ viewing: false }))
    const scope = scopeWith([shown])
    await push(scope, done)
    expect(scope.clients.matchAll).toHaveBeenCalledWith({
      type: 'window',
      includeUncontrolled: true,
    })
    const [message, transfer] = shown.postMessage.mock.calls[0]!
    expect(message).toEqual({ type: 'alweice-viewing?', session: 'S1', machine: 'local' })
    expect(transfer).toHaveLength(1)
    expect(typeof (transfer![0] as FakePort).reply).toBe('function')
  })
})

describe("another machine's push (PRD-34)", () => {
  const remote = { ...done, title: 'Fix', machine: { id: 'a', name: 'dev-box' } }

  it('says the machine, and its tag and data hold it', async () => {
    for (const [kind, body] of [
      ['needs_you', 'Needs you · dev-box'],
      ['done', 'Done · dev-box'],
      ['failed', 'Failed · dev-box'],
    ]) {
      const scope = scopeWith([])
      await push(scope, { ...remote, kind })
      expect(scope.registration.showNotification).toHaveBeenCalledExactlyOnceWith('Fix', {
        body,
        ...ICONS,
        tag: 'session-a:S1',
        renotify: true,
        data: { session: 'S1', machine: 'a' },
      })
    }
    const untitled = scopeWith([])
    await push(untitled, { ...remote, title: '' })
    expect(untitled.registration.showNotification.mock.calls[0]![0]).toBe('New conversation')
  })

  it("a machine it can't read is something it can't read", async () => {
    for (const machine of ['a', { id: 'a' }, { id: 1, name: 'x' }, { id: 'a', name: 2 }, null]) {
      const viewer = tab('visible', () => ({ viewing: true }))
      const scope = scopeWith([viewer])
      await push(scope, { ...remote, machine })
      expect(scope.registration.showNotification, JSON.stringify(machine)).toHaveBeenCalledWith(
        'Alweice Hub',
        {
          body: 'Something changed in Alweice Hub.',
          ...ICONS,
          tag: 'alweice-other',
          data: { session: null, machine: null },
        },
      )
      expect(scope.clients.matchAll).not.toHaveBeenCalled()
    }
  })

  it('asks the tabs about that machine', async () => {
    const shown = tab('visible', () => ({ viewing: false }))
    const scope = scopeWith([shown])
    await push(scope, remote)
    expect(shown.postMessage.mock.calls[0]![0]).toEqual({
      type: 'alweice-viewing?',
      session: 'S1',
      machine: 'a',
    })
    expect(scope.registration.showNotification).toHaveBeenCalledOnce()

    const viewer = tab('visible', (session, machine) => ({
      viewing: session === 'S1' && machine === 'a',
    }))
    const there = scopeWith([viewer])
    await push(there, remote)
    expect(there.registration.showNotification).not.toHaveBeenCalled()
    const here = scopeWith([viewer])
    await push(here, done)
    expect(viewer.postMessage.mock.calls.at(-1)![0]).toEqual({
      type: 'alweice-viewing?',
      session: 'S1',
      machine: 'local',
    })
    expect(here.registration.showNotification).toHaveBeenCalledOnce()
  })
})

describe("a transfer's push (PRD-39)", () => {
  const ended = { v: 1, kind: 'transfer', event: 'done', id: 'T1', name: 'photos', to: 'linux-41' }
  const stuck = (wait: unknown) => ({ ...ended, event: 'stuck', wait })
  const shows = (title: string, body: string) => ({
    title,
    options: { body, ...ICONS, tag: 'transfer-T1', renotify: true, data: { transfers: true } },
  })

  it('says how it ended or why it waits, what went where', async () => {
    const cases: [unknown, { title: string; options: NoticeOptions }][] = [
      [ended, shows('Transfer done', 'photos → linux-41')],
      [
        { ...ended, event: 'partial', failed: 3 },
        shows('Transfer partly done', 'photos → linux-41 · 3 failed'),
      ],
      [{ ...ended, event: 'failed' }, shows('Transfer failed', 'photos → linux-41')],
      [
        stuck({ machine: 'linux-41', why: 'offline', need: null }),
        shows('Transfer stuck', 'photos → linux-41 · linux-41 is offline'),
      ],
      [
        stuck({ machine: 'linux-41', why: 'link', need: null }),
        shows('Transfer stuck', 'photos → linux-41 · linux-41 is offline'),
      ],
      [
        stuck({ machine: 'linux-41', why: 'incompatible', need: '0.11.0' }),
        shows('Transfer stuck', 'photos → linux-41 · linux-41 needs Hub 0.11.0'),
      ],
      [
        stuck({ machine: 'linux-41', why: 'updating', need: null }),
        shows('Transfer stuck', 'photos → linux-41 · linux-41 is updating'),
      ],
      [{ ...ended, to: null }, shows('Transfer done', 'photos → This computer')],
      [
        stuck({ machine: null, why: 'incompatible', need: '0.11.0' }),
        shows('Transfer stuck', 'photos → linux-41 · This computer needs Hub 0.11.0'),
      ],
    ]
    for (const [content, { title, options }] of cases) {
      const scope = scopeWith([])
      await push(scope, content)
      expect(scope.registration.showNotification, JSON.stringify(content)).toHaveBeenCalledWith(
        title,
        options,
      )
    }
  })

  it("shows something for what it can't read", async () => {
    const unreadable: unknown[] = [
      { ...ended, event: 'cancelled' },
      { ...ended, event: 'toString' },
      { ...ended, name: 7 },
      { ...ended, name: undefined },
      { ...ended, id: 1 },
      { ...ended, to: 5 },
      { ...ended, v: 2 },
      { ...ended, event: 'partial' },
      stuck(null),
      stuck({ machine: 'linux-41', why: 'exploded', need: null }),
      stuck({ machine: 7, why: 'offline', need: null }),
      stuck({ machine: 'linux-41', why: 'incompatible', need: null }),
    ]
    for (const content of unreadable) {
      const viewer = tab('visible', () => ({ viewing: true }), () => ({ viewing: true }))
      const scope = scopeWith([viewer])
      await push(scope, content)
      expect(scope.registration.showNotification, JSON.stringify(content)).toHaveBeenCalledWith(
        'Alweice Hub',
        {
          body: 'Something changed in Alweice Hub.',
          ...ICONS,
          tag: 'alweice-other',
          data: { session: null, machine: null },
        },
      )
      expect(scope.clients.matchAll).not.toHaveBeenCalled()
    }
  })

  it('a tab with the transfers list open stops it', async () => {
    const other = tab('visible', () => ({ viewing: true }), () => ({ viewing: false }))
    const viewer = tab('visible', 'silent', () => ({ viewing: true }))
    const scope = scopeWith([other, viewer])
    await push(scope, ended)
    for (const t of [other, viewer]) {
      const [message, transfer] = t.postMessage.mock.calls[0]!
      expect(message).toEqual({ type: 'alweice-viewing-transfers?' })
      expect(transfer).toHaveLength(1)
    }
    expect(scope.registration.showNotification).not.toHaveBeenCalled()
  })

  it('shows unless a tab in front says yes', async () => {
    const hidden = tab('hidden', 'silent', () => ({ viewing: true }))
    for (const tabs of [
      [],
      [hidden],
      [tab('visible', () => ({ viewing: true }), () => ({ viewing: false }))],
      [tab('visible', 'silent', () => 'yes')],
    ]) {
      const scope = scopeWith(tabs)
      await push(scope, ended)
      expect(scope.registration.showNotification).toHaveBeenCalledOnce()
    }
    expect(hidden.postMessage).not.toHaveBeenCalled()

    vi.useFakeTimers()
    const silent = tab('visible')
    const scope = scopeWith([silent])
    const handled = push(scope, ended)
    await vi.advanceTimersByTimeAsync(VIEWING_TIMEOUT_MS - 1)
    expect(silent.postMessage).toHaveBeenCalledOnce()
    expect(scope.registration.showNotification).not.toHaveBeenCalled()
    await vi.advanceTimersByTimeAsync(1)
    await handled
    expect(scope.registration.showNotification).toHaveBeenCalledOnce()
  })
})

describe('a push about plugins (PRD-67)', () => {
  const updated = (plugins: unknown, over: object = {}) => ({
    v: 1,
    kind: 'plugins',
    id: 'P1',
    event: 'updated',
    plugins,
    more: 0,
    ...over,
  })
  const failed = (problems: unknown, over: object = {}) => ({
    v: 1,
    kind: 'plugins',
    id: 'P1',
    event: 'failed',
    problems,
    more: 0,
    ...over,
  })
  const jira = { name: 'jira', version: '1.14.0', off: [] }
  const update = (name: string, why?: object) => ({ kind: 'update', name, ...(why && { why }) })
  const check = (name: string, why?: object) => ({ kind: 'check', name, ...(why && { why }) })
  const inUse = { code: 'IN_USE', message: 'the core said' }
  const noGit = { code: 'GIT_NOT_FOUND', message: 'the core said' }
  const devBox = { machine: { id: 'M1', name: 'dev-box' } }

  async function shown(content: unknown) {
    const scope = scopeWith([])
    await push(scope, content)
    expect(scope.registration.showNotification).toHaveBeenCalledOnce()
    const [title, options] = scope.registration.showNotification.mock.calls[0]!
    return { title, options }
  }
  const said = async (content: unknown) => {
    const { title, options } = await shown(content)
    return [title, options.body]
  }

  it.each<[string, unknown, string, string]>([
    [
      'updated',
      updated([{ name: 'dev-team', version: '3.7.0', off: [] }, jira]),
      'Plugins updated',
      'dev-team 3.7.0, jira 1.14.0',
    ],
    [
      'updated, one without a version',
      updated([jira, { name: 'qadb', version: null, off: [] }]),
      'Plugins updated',
      'jira 1.14.0, qadb',
    ],
    [
      'updated, turned off in an agent',
      updated([{ name: 'qadb', version: '1.4.0', off: ['Codex'] }]),
      'Plugins updated',
      'qadb 1.4.0 (turned off in Codex)',
    ],
    [
      'updated, without a version and turned off in two agents',
      updated([{ name: 'qadb', version: null, off: ['Codex', 'work'] }, jira]),
      'Plugins updated',
      'qadb (turned off in Codex, work), jira 1.14.0',
    ],
    [
      'one not updated',
      failed([update('qadb', inUse)]),
      "Couldn't update qadb",
      'Some of its files are in use. End the conversations that use it, then try again.',
    ],
    [
      'one that cannot be installed',
      failed([
        update('qadb', { code: 'CANT_INSTALL', message: 'm', blocked: 'extras', extras: ['hooks'] }),
      ]),
      "Couldn't update qadb",
      "A newer version can't be installed: it also has hooks.",
    ],
    [
      'one that failed in the agents',
      failed([
        update('qadb', {
          code: 'AGENTS_FAILED',
          message: 'm',
          failures: [
            { agent: 'Codex', message: 'no such folder' },
            { agent: 'work', message: 'not signed in' },
          ],
        }),
      ]),
      "Couldn't update qadb",
      'Codex: no such folder\nwork: not signed in',
    ],
    [
      'two not updated',
      failed([update('qadb'), update('zephyr')]),
      "Couldn't update 2 plugins",
      'qadb, zephyr',
    ],
    [
      'one not checked',
      failed([check('agent-plugins', { code: 'DOWNLOAD_FAILED', message: 'fatal: not found' })]),
      "Couldn't check agent-plugins for updates",
      'fatal: not found',
    ],
    [
      'two not checked',
      failed([check('agent-plugins'), check('qa-agent-skills')]),
      "Couldn't check for updates",
      'agent-plugins, qa-agent-skills',
    ],
    [
      'one of each',
      failed([update('qadb'), check('agent-plugins')]),
      "Couldn't update some plugins",
      'qadb, agent-plugins',
    ],
  ])('says it: %s', async (_name, content, title, body) => {
    expect(await said(content)).toEqual([title, body])
  })

  it('says which machine when it is another one', async () => {
    const theirs = await shown(updated([jira], devBox))
    expect(theirs.title).toBe('Plugins updated · dev-box')
    expect(theirs.options.body).toBe('jira 1.14.0')
    expect(theirs.options.data).toEqual({ plugins: true, machine: 'M1' })
    expect(await said(failed([update('qadb', noGit)], devBox))).toEqual([
      "Couldn't update qadb · dev-box",
      "Git isn't installed on dev-box.",
    ])
    expect(await said(failed([update('qadb', noGit)]))).toEqual([
      "Couldn't update qadb",
      "Git isn't installed on this computer.",
    ])
  })

  it('says how many did not fit', async () => {
    const more = { more: 3 }
    expect(await said(updated([jira], more))).toEqual(['Plugins updated', 'jira 1.14.0, and 3 more'])
    const some = "Couldn't update some plugins"
    expect(await said(failed([update('qadb')], more))).toEqual([some, 'qadb, and 3 more'])
    expect(await said(failed([update('qadb'), update('zephyr')], more))).toEqual([
      some,
      'qadb, zephyr, and 3 more',
    ])
    expect(await said(failed([update('qadb'), check('agent-plugins')], more))).toEqual([
      some,
      'qadb, agent-plugins, and 3 more',
    ])
    const checks = "Couldn't check for updates"
    expect(await said(failed([check('agent-plugins')], more))).toEqual([
      checks,
      'agent-plugins, and 3 more',
    ])
    expect(await said(failed([check('agent-plugins'), check('qa-agent-skills')], more))).toEqual([
      checks,
      'agent-plugins, qa-agent-skills, and 3 more',
    ])
  })

  it('without `more`, everything fitted', async () => {
    expect(await said(updated([jira], { more: undefined }))).toEqual([
      'Plugins updated',
      'jira 1.14.0',
    ])
  })

  it.each<[string, unknown]>([
    ['an event nobody knows here', updated([jira], { event: 'removed' })],
    ['no plugins', updated([])],
    ['plugins that are no list', updated({ 0: jira })],
    ["a plugin's name", updated([{ ...jira, name: 7 }])],
    ['a version', updated([{ ...jira, version: 2 }])],
    ['the agents it is off in', updated([{ ...jira, off: 'Codex' }])],
    ['no problems', failed([])],
    ['problems that are no list', failed('qadb')],
    ["a problem's name", failed([{ kind: 'update', name: null, why: inUse }])],
    ["a problem's kind", failed([{ kind: 'remove', name: 'qadb', why: inUse }])],
    ['a machine without a name', updated([jira], { machine: { id: 'M1' } })],
    ['a machine that is a text', updated([jira], { machine: 'M1' })],
    ['another version', updated([jira], { v: 2 })],
    ['no id', updated([jira], { id: undefined })],
    ['how many more', updated([jira], { more: '3' })],
    ['one problem without why', failed([update('qadb')])],
    ['a code', failed([update('qadb', { code: 7, message: 'm' })])],
    ['a message', failed([update('qadb', { code: 'IN_USE' })])],
    ['what it is blocked by', failed([update('qadb', { code: 'CANT_INSTALL', message: 'm' })])],
    ['which agents failed', failed([update('qadb', { code: 'AGENTS_FAILED', message: 'm' })])],
  ])("shows something for what it can't read: %s", async (_name, content) => {
    expect(await shown(content)).toEqual({
      title: 'Alweice Hub',
      options: {
        body: 'Something changed in Alweice Hub.',
        ...ICONS,
        tag: 'alweice-other',
        data: { session: null, machine: null },
      },
    })
  })

  it('each push is a notice of its own', async () => {
    const first = await shown(updated([jira]))
    expect(first.options).toEqual({
      body: 'jira 1.14.0',
      ...ICONS,
      tag: 'plugins-P1',
      renotify: true,
      data: { plugins: true, machine: 'local' },
    })
    const second = await shown(updated([jira], { id: 'P2' }))
    expect(second.options.tag).toBe('plugins-P2')
  })

  it('shows without asking the tabs, also one with the plugins open', async () => {
    const viewer = tab('visible', () => ({ viewing: true }), () => ({ viewing: true }))
    const scope = scopeWith([viewer])
    await push(scope, updated([jira]))
    expect(viewer.postMessage).not.toHaveBeenCalled()
    expect(scope.registration.showNotification).toHaveBeenCalledOnce()
  })
})

describe('a click on a notice', () => {
  it('a click brings the first tab to S1', async () => {
    const first = tab('hidden')
    const second = tab('visible')
    const scope = scopeWith([first, second])
    const close = await click(scope, { session: 'S1' })
    expect(close).toHaveBeenCalledOnce()
    expect(scope.clients.matchAll).toHaveBeenCalledWith({
      type: 'window',
      includeUncontrolled: true,
    })
    expect(first.focus).toHaveBeenCalledOnce()
    expect(sent(first)).toEqual([
      { type: 'alweice-open', session: 'S1', machine: 'local' },
    ])
    expect(second.focus).not.toHaveBeenCalled()
    expect(sent(second)).toEqual([])
    expect(scope.clients.openWindow).not.toHaveBeenCalled()
  })

  it('a click with no tab opens one', async () => {
    const scope = scopeWith([])
    const close = await click(scope, { session: 'S1' })
    expect(close).toHaveBeenCalledOnce()
    expect(scope.clients.openWindow).toHaveBeenCalledExactlyOnceWith(
      '/sessions/S1?from=notification',
    )
    const odd = scopeWith([])
    await click(odd, { session: '../x?y#z' })
    expect(odd.clients.openWindow).toHaveBeenCalledWith(
      '/sessions/..%2Fx%3Fy%23z?from=notification',
    )
  })

  it("a click on another machine's notice (PRD-34)", async () => {
    const none = scopeWith([])
    await click(none, { session: 'S1', machine: 'a' })
    expect(none.clients.openWindow).toHaveBeenCalledExactlyOnceWith(
      '/m/a/sessions/S1?from=notification',
    )
    const odd = scopeWith([])
    await click(odd, { session: 'S/1', machine: 'a b' })
    expect(odd.clients.openWindow).toHaveBeenCalledWith('/m/a%20b/sessions/S%2F1?from=notification')
    const local = scopeWith([])
    await click(local, { session: 'S1', machine: null })
    expect(local.clients.openWindow).toHaveBeenCalledWith('/sessions/S1?from=notification')

    const first = tab('visible')
    const some = scopeWith([first, tab('visible')])
    await click(some, { session: 'S1', machine: 'a' })
    expect(first.focus).toHaveBeenCalledOnce()
    expect(sent(first)).toEqual([
      { type: 'alweice-open', session: 'S1', machine: 'a' },
    ])

    for (const data of [
      { session: 'S1', machine: null },
      { session: 'S1' },
      { session: 'S1', machine: 5 },
      { session: 'S1', machine: { id: 'a' } },
    ]) {
      const t = tab('visible')
      await click(scopeWith([t]), data)
      expect(sent(t), JSON.stringify(data)).toEqual([
        { type: 'alweice-open', session: 'S1', machine: 'local' },
      ])
    }
  })

  it('a click on a notice without a conversation', async () => {
    for (const data of [{ session: null }, null, { session: 5 }]) {
      const none = scopeWith([])
      await click(none, data)
      expect(none.clients.openWindow).toHaveBeenCalledExactlyOnceWith('/')

      const first = tab('visible')
      const second = tab('visible')
      const some = scopeWith([first, second])
      await click(some, data)
      expect(first.focus).toHaveBeenCalledOnce()
      expect(first.postMessage).not.toHaveBeenCalled()
      expect(second.focus).not.toHaveBeenCalled()
      expect(some.clients.openWindow).not.toHaveBeenCalled()
    }
  })
})

describe("a click on a transfer's notice (PRD-39)", () => {
  it('brings the first tab to the transfers list', async () => {
    const first = tab('hidden')
    const second = tab('visible')
    const scope = scopeWith([first, second])
    const close = await click(scope, { transfers: true })
    expect(close).toHaveBeenCalledOnce()
    expect(first.focus).toHaveBeenCalledOnce()
    expect(sent(first)).toEqual([{ type: 'alweice-open-transfers' }])
    expect(second.focus).not.toHaveBeenCalled()
    expect(sent(second)).toEqual([])
    expect(scope.clients.openWindow).not.toHaveBeenCalled()
  })

  it('opens the transfers list when there is no tab', async () => {
    const scope = scopeWith([])
    const close = await click(scope, { transfers: true })
    expect(close).toHaveBeenCalledOnce()
    expect(scope.clients.openWindow).toHaveBeenCalledExactlyOnceWith('/?transfers')
  })

  it('only `transfers: true` is a transfer', async () => {
    for (const data of [{ transfers: 'yes' }, { transfers: 1 }]) {
      const none = scopeWith([])
      await click(none, data)
      expect(none.clients.openWindow, JSON.stringify(data)).toHaveBeenCalledExactlyOnceWith('/')
    }
  })
})

describe('a push about an update of the Hub (PRD-78)', () => {
  const done = { v: 1, kind: 'hub-update', machine: null, status: 'done', version: '0.22.0' }
  const failed = { v: 1, kind: 'hub-update', machine: null, status: 'failed', message: 'No space.' }
  const machine = { id: 'M1', name: 'dev-box' }
  const shown = async (content: unknown) => {
    const scope = scopeWith([])
    await push(scope, content)
    expect(scope.registration.showNotification).toHaveBeenCalledOnce()
    return scope.registration.showNotification.mock.calls[0]!
  }

  it.each<[string, unknown, string, string, string]>([
    ['done here', done, 'Alweice Hub was updated to 0.22.0', 'This computer', 'local'],
    ['failed here', failed, "Couldn't update Alweice Hub", 'No space.', 'local'],
    [
      'done there',
      { ...done, machine },
      'Alweice Hub was updated to 0.22.0 · dev-box',
      'dev-box',
      'M1',
    ],
    [
      'failed there',
      { ...failed, machine },
      "Couldn't update Alweice Hub · dev-box",
      'No space.',
      'M1',
    ],
  ])('says how it ended: %s', async (_name, content, title, body, id) => {
    expect(await shown(content)).toEqual([
      title,
      { body, ...ICONS, tag: `hub-update-${id}`, renotify: true, data: { hub: true } },
    ])
  })

  it.each<[string, unknown]>([
    ['another version of the push', { ...done, v: 2 }],
    ['no machine at all', { ...done, machine: undefined }],
    ['a machine without a name', { ...done, machine: { id: 'M1' } }],
    ['a machine that is a text', { ...done, machine: 'M1' }],
    ['a status nobody knows here', { ...done, status: 'waiting' }],
    ['done without a version', { ...done, version: undefined }],
    ['a version that is no text', { ...done, version: 22 }],
    ['failed without a message', { ...failed, message: undefined }],
  ])("shows something for what it can't read: %s", async (_name, content) => {
    const [title, options] = await shown(content)
    expect([title, options.body]).toEqual(['Alweice Hub', 'Something changed in Alweice Hub.'])
  })

  it('a click brings the most recent main window to the front, and changes nothing in it', async () => {
    const windows = [windowOf('A', false), windowOf('B', true), windowOf('A', true)]
    const scope = scopeWith(windows)
    const close = await click(scope, { hub: true })
    expect(close).toHaveBeenCalledOnce()
    expect(windows.map((w) => w.focus.mock.calls.length)).toEqual([0, 1, 0])
    expect(windows.map(sent)).toEqual([[], [], []])
    expect(scope.clients.openWindow).not.toHaveBeenCalled()
  })

  it('a click opens the Hub when there is no main window', async () => {
    const detached = windowOf('A', false)
    for (const windows of [[], [detached]]) {
      const scope = scopeWith(windows)
      await click(scope, { hub: true })
      expect(scope.clients.openWindow).toHaveBeenCalledExactlyOnceWith('/')
    }
    expect(detached.focus).not.toHaveBeenCalled()
  })
})

describe('a click on a notice about plugins (PRD-67)', () => {
  const theirs = { plugins: true, machine: 'M1' }

  it('brings the most recent main window to the plugins of that machine', async () => {
    const windows = [windowOf('A', false, true), windowOf('B', true), windowOf('A', true, true)]
    const scope = scopeWith(windows)
    const close = await click(scope, theirs)
    expect(close).toHaveBeenCalledOnce()
    expect(windows.map((w) => w.focus.mock.calls.length)).toEqual([0, 1, 0])
    expect(windows.map(sent)).toEqual([[], [{ type: 'alweice-open-plugins', machine: 'M1' }], []])
    expect(scope.clients.openWindow).not.toHaveBeenCalled()

    const own = windowOf('A', true)
    await click(scopeWith([own]), { plugins: true, machine: 'local' })
    expect(sent(own)).toEqual([{ type: 'alweice-open-plugins', machine: 'local' }])
  })

  it('opens a window when there is no main one', async () => {
    const detached = windowOf('A', false)
    for (const windows of [[], [detached]]) {
      const scope = scopeWith(windows)
      await click(scope, theirs)
      expect(scope.clients.openWindow).toHaveBeenCalledExactlyOnceWith('/?plugins=M1')
    }
    expect(detached.focus).not.toHaveBeenCalled()
    expect(sent(detached)).toEqual([])
  })

  it('opens this machine for `local`, and the id is only ever a value', async () => {
    for (const [machine, address] of [
      ['local', '/?plugins=local'],
      ['a&b=/#', '/?plugins=a%26b%3D%2F%23'],
      [undefined, '/?plugins=local'],
    ]) {
      const scope = scopeWith([])
      await click(scope, { plugins: true, machine })
      expect(scope.clients.openWindow).toHaveBeenCalledExactlyOnceWith(address)
    }
  })

  it('only `plugins: true` is about plugins: the older notices go where they did', async () => {
    for (const [data, address] of [
      [{ plugins: 'yes', machine: 'M1' }, '/'],
      [{ session: null, machine: null }, '/'],
      [{ transfers: true }, '/?transfers'],
      [{ session: 'S1' }, '/sessions/S1?from=notification'],
    ] as const) {
      const scope = scopeWith([])
      await click(scope, data)
      expect(scope.clients.openWindow, JSON.stringify(data)).toHaveBeenCalledExactlyOnceWith(address)
    }
  })
})

describe('a push about a schedule', () => {
  const problem = { v: 1, kind: 'schedule', schedule: '01J', name: 'Daily work' }
  const shown = async (content: unknown) => {
    const scope = scopeWith([])
    await push(scope, content)
    expect(scope.registration.showNotification).toHaveBeenCalledOnce()
    return scope.registration.showNotification.mock.calls[0]!
  }

  it('says which one failed', async () => {
    expect(await shown(problem)).toEqual([
      'Daily work',
      {
        body: 'Failed',
        ...ICONS,
        tag: 'schedule-01J',
        renotify: true,
        data: { schedule: '01J' },
      },
    ])
  })

  it('says which machine it waits for', async () => {
    const [title, options] = await shown({ ...problem, waitsFor: 'wc-41' })
    expect([title, options.body]).toEqual(['Daily work', 'Waiting for wc-41'])
  })

  it.each<[string, unknown]>([
    ['another version of the push', { ...problem, v: 2 }],
    ['an empty name', { ...problem, name: '' }],
    ['a name that is no text', { ...problem, name: 7 }],
    ['a schedule that is no text', { ...problem, schedule: 7 }],
  ])("shows something for what it can't read: %s", async (_name, content) => {
    const [title, options] = await shown(content)
    expect([title, options.body]).toEqual(['Alweice Hub', 'Something changed in Alweice Hub.'])
  })

  it('a click brings the most recent main window to the schedule', async () => {
    const windows = [windowOf('A', false, true), windowOf('B', true), windowOf('A', true, true)]
    const scope = scopeWith(windows)
    const close = await click(scope, { schedule: '01J' })
    expect(close).toHaveBeenCalledOnce()
    expect(windows.map((w) => w.focus.mock.calls.length)).toEqual([0, 1, 0])
    expect(windows.map(sent)).toEqual([
      [],
      [{ type: 'alweice-open-schedule', schedule: '01J' }],
      [],
    ])
    expect(scope.clients.openWindow).not.toHaveBeenCalled()
  })

  it('a click opens a window when there is no main one, and the id is only ever a value', async () => {
    const detached = windowOf('A', false)
    for (const [windows, schedule, address] of [
      [[], '01J', '/?schedule=01J'],
      [[detached], '01J', '/?schedule=01J'],
      [[], 'a&b=/#', '/?schedule=a%26b%3D%2F%23'],
    ] as const) {
      const scope = scopeWith([...windows])
      await click(scope, { schedule })
      expect(scope.clients.openWindow).toHaveBeenCalledExactlyOnceWith(address)
    }
    expect(detached.focus).not.toHaveBeenCalled()
  })
})

describe('which window a click on a notice goes to (PRD-42)', () => {
  const OPEN = { type: 'alweice-open', session: 'S1', machine: 'local' }

  async function picked(windows: ReturnType<typeof tab>[], data: unknown = { session: 'S1' }) {
    const scope = scopeWith(windows)
    await click(scope, data)
    const chosen = windows.filter((w) => w.focus.mock.calls.length > 0)
    expect(chosen).toHaveLength(1)
    expect(chosen[0]!.focus).toHaveBeenCalledOnce()
    for (const w of windows) expect(sent(w)).toHaveLength(w === chosen[0] ? 1 : 0)
    expect(scope.clients.openWindow).not.toHaveBeenCalled()
    return windows.indexOf(chosen[0]!)
  }

  it('the detached window that has the conversation', async () => {
    expect(await picked([windowOf('A', true), windowOf('A', false, true)])).toBe(1)
  })

  it('the most recently used group that has it', async () => {
    const windows = [windowOf('B', true), windowOf('A', true, true), windowOf('B', false, true)]
    expect(await picked(windows)).toBe(2)
  })

  it('a group without it is passed over, however recent', async () => {
    const windows = [windowOf('B', true), windowOf('A', true), windowOf('A', false, true)]
    expect(await picked(windows)).toBe(2)
  })

  it('the most recent of two in a group that both have it', async () => {
    const windows = [windowOf('A', true), windowOf('A', false, true), windowOf('A', false, true)]
    expect(await picked(windows)).toBe(1)
  })

  it('without one that has it, the most recent main window', async () => {
    const windows = [windowOf('A', false), windowOf('A', true), windowOf('B', true)]
    expect(await picked(windows)).toBe(1)
  })

  it('without a main window either, the most recent one', async () => {
    expect(await picked([windowOf('A', false), windowOf('B', false)])).toBe(0)
  })

  it('asks every window at once about the conversation of that machine', async () => {
    const hidden = tab('hidden', 'silent', 'silent', (session, machine) => ({
      has: session === 'S1' && machine === 'a',
      main: false,
      group: 'A',
    }))
    const windows = [windowOf('A', true), hidden]
    expect(await picked(windows, { session: 'S1', machine: 'a' })).toBe(1)
    for (const w of windows) {
      const [message, transfer] = w.postMessage.mock.calls[0]!
      expect(message).toEqual({ type: 'alweice-where?', session: 'S1', machine: 'a' })
      expect(transfer).toHaveLength(1)
    }
  })

  it('silent windows count as main windows without it, after one wait for them all', async () => {
    vi.useFakeTimers()
    const detached = windowOf('A', false)
    const old = tab('visible')
    const frozen = tab('hidden')
    const scope = scopeWith([detached, old, frozen])
    const { done } = startClick(scope, { session: 'S1' })
    await vi.advanceTimersByTimeAsync(0)
    for (const w of [detached, old, frozen]) expect(w.postMessage).toHaveBeenCalledOnce()
    await vi.advanceTimersByTimeAsync(VIEWING_TIMEOUT_MS - 1)
    expect(old.focus).not.toHaveBeenCalled()
    await vi.advanceTimersByTimeAsync(1)
    await done
    expect(old.focus).toHaveBeenCalledOnce()
    expect(sent(old)).toEqual([OPEN])
    expect(detached.focus).not.toHaveBeenCalled()
    expect(frozen.focus).not.toHaveBeenCalled()

    expect(await picked([tab('visible'), windowOf('A', false, true)])).toBe(1)
  })

  it('does not wait once every window answered', async () => {
    vi.useFakeTimers()
    const main = windowOf('A', true)
    const { done } = startClick(scopeWith([windowOf('A', false), main]), { session: 'S1' })
    await vi.advanceTimersByTimeAsync(0)
    await done
    expect(main.focus).toHaveBeenCalledOnce()
    expect(vi.getTimerCount()).toBe(0)
  })

  it("an answer it can't read counts as none", async () => {
    for (const answer of [
      null,
      'yes',
      7,
      {},
      { has: 'true', main: false, group: 'A' },
      { has: true, main: 0, group: 'A' },
      { has: true, main: false },
      { has: true, main: false, group: null },
    ]) {
      const odd = () => tab('visible', 'silent', 'silent', () => answer)
      const why = JSON.stringify(answer)
      expect(await picked([odd(), windowOf('A', false, true)]), why).toBe(1)
      expect(await picked([windowOf('A', false), odd()]), why).toBe(1)
    }
  })

  it('comes to the front first, and opens it even when it cannot', async () => {
    const w = windowOf('A', true, true)
    await picked([w])
    expect(sent(w)).toEqual([OPEN])
    expect(w.focus.mock.invocationCallOrder[0]).toBeLessThan(
      w.postMessage.mock.invocationCallOrder.at(-1)!,
    )

    const stuck = windowOf('A', true, true)
    stuck.focus.mockRejectedValue(new Error('not allowed'))
    await picked([stuck])
    expect(sent(stuck)).toEqual([OPEN])
  })

  it("a transfer's notice goes to the most recent main window", async () => {
    const windows = [windowOf('A', false, true), windowOf('B', true), windowOf('A', true, true)]
    expect(await picked(windows, { transfers: true })).toBe(1)
    expect(windows[1]!.postMessage.mock.calls[0]![0]).toEqual({
      type: 'alweice-where?',
      session: '',
      machine: 'local',
    })
    expect(sent(windows[1]!)).toEqual([{ type: 'alweice-open-transfers' }])
  })

  it("a transfer's notice opens a window when there is no main one", async () => {
    const windows = [windowOf('A', false), windowOf('B', false)]
    const scope = scopeWith(windows)
    await click(scope, { transfers: true })
    expect(scope.clients.openWindow).toHaveBeenCalledExactlyOnceWith('/?transfers')
    for (const w of windows) {
      expect(w.focus).not.toHaveBeenCalled()
      expect(sent(w)).toEqual([])
    }
  })
})

describe('a subscription the browser replaced', () => {
  const KEY = 'BPx2kq4nBk3n8Zl0dQ'
  const GIVEN = { endpoint: 'https://push.example/given', expirationTime: null, keys: { p256dh: 'P', auth: 'A' } }

  async function change(scope: ReturnType<typeof scopeWith>, event: Partial<SubscriptionChangeEventLike>) {
    let done: Promise<unknown> | null = null
    onSubscriptionChange(scope as unknown as SwScope, {
      ...event,
      waitUntil: (p) => {
        done = p
      },
    })
    expect(done).not.toBeNull()
    return done!.then(
      () => true,
      () => false,
    )
  }

  const reply = (status: number, body?: unknown) =>
    new Response(body === undefined ? null : JSON.stringify(body), { status })

  it('resubscribes with the new subscription', async () => {
    const scope = scopeWith([])
    scope.fetch.mockResolvedValue(reply(204))
    expect(await change(scope, { newSubscription: { toJSON: () => GIVEN } })).toBe(true)
    expect(scope.fetch).toHaveBeenCalledExactlyOnceWith('/api/push/subscription', {
      method: 'PUT',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ ...GIVEN, test: false }),
    })
    expect(scope.registration.pushManager.subscribe).not.toHaveBeenCalled()
  })

  it('subscribes again when the browser gives none', async () => {
    for (const event of [{}, { newSubscription: null, oldSubscription: { toJSON: () => GIVEN } }]) {
      const scope = scopeWith([])
      scope.fetch.mockImplementation(async (input: string) =>
        input === '/api/push/key' ? reply(200, { publicKey: KEY }) : reply(204),
      )
      expect(await change(scope, event)).toBe(true)
      expect(scope.fetch.mock.calls.map(([input, init]) => [input, init?.method ?? 'GET'])).toEqual([
        ['/api/push/key', 'GET'],
        ['/api/push/subscription', 'PUT'],
      ])
      expect(scope.fetch.mock.calls[0]![1]).toEqual({ credentials: 'same-origin' })
      expect(scope.registration.pushManager.subscribe).toHaveBeenCalledExactlyOnceWith({
        userVisibleOnly: true,
        applicationServerKey: fromBase64url(KEY),
      })
      expect(scope.fetch.mock.invocationCallOrder[0]).toBeLessThan(
        scope.registration.pushManager.subscribe.mock.invocationCallOrder[0]!,
      )
      expect(JSON.parse(scope.fetch.mock.calls[1]![1]!.body as string)).toEqual({
        ...SUBSCRIBED,
        test: false,
      })
    }
  })

  it('gives up quietly', async () => {
    const locked = scopeWith([])
    locked.fetch.mockResolvedValue(reply(423, { error: { code: 'LOCKED', message: 'Locked.' } }))
    expect(await change(locked, { newSubscription: { toJSON: () => GIVEN } })).toBe(true)
    expect(locked.fetch).toHaveBeenCalledOnce()

    const unreachable = scopeWith([])
    unreachable.fetch.mockRejectedValue(new TypeError('Failed to fetch'))
    expect(await change(unreachable, { newSubscription: { toJSON: () => GIVEN } })).toBe(true)
    expect(unreachable.fetch).toHaveBeenCalledOnce()

    const noKey = scopeWith([])
    noKey.fetch.mockResolvedValue(reply(423, { error: { code: 'LOCKED', message: 'Locked.' } }))
    expect(await change(noKey, {})).toBe(true)
    expect(noKey.fetch).toHaveBeenCalledOnce()
    expect(noKey.registration.pushManager.subscribe).not.toHaveBeenCalled()

    const cantSubscribe = scopeWith([])
    cantSubscribe.fetch.mockResolvedValue(reply(200, { publicKey: KEY }))
    cantSubscribe.registration.pushManager.subscribe.mockRejectedValue(new Error('no'))
    expect(await change(cantSubscribe, {})).toBe(true)
    expect(cantSubscribe.fetch).toHaveBeenCalledOnce()
  })
})
