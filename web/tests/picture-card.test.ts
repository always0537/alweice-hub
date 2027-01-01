import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { nextTick } from 'vue'
import type { Item, Session } from '../src/api'
import { session as hub } from '../src/session'
import { sessionsState } from '../src/sessions'
import { texts } from '../src/texts'
import {
  answer,
  calls,
  error,
  lastSocket,
  later,
  open,
  sessionOf,
  setTouchPrimary,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

beforeEach(() => {
  sessionsState.sessions = null
  sessionsState.hasAgents = null
})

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

const ID = '3b9e'.padEnd(32, '0')

async function openS1(items: Item[], session: Partial<Session> = { state: 'ended' }) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents: [agent] } })
  answer('GET /api/sessions', {
    status: 200,
    body: { sessions: [sessionOf('S1', session)], seq: 0, run: 'R' },
  })
  answer('GET /api/sessions/S1/items', {
    status: 200,
    body: {
      items,
      unavailable: false,
      session: sessionOf('S1', { state: 'running', ...session }),
      pending: [],
      queued: [],
      turnRunning: session.state === 'running',
      seq: 5,
      model: null,
      mode: null,
      models: [],
      modes: [],
    },
  })
  await open('/sessions/S1')
  lastSocket().serverOpen()
  lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
  await settle()
}

const u = (text = 'draw it'): Item => ({ type: 'user', text })
const pic = (over: Record<string, unknown> = {}): Item =>
  ({
    type: 'tool',
    title: 'Flow',
    ok: true,
    toolCallId: 'p1',
    kind: 'picture',
    target: 'Flow',
    input: null,
    output: `Shown in the conversation as picture ${ID}.`,
    diff: null,
    truncated: false,
    picture: { id: ID, path: 'C:\\d\\flow.html', title: 'Flow' },
    ...over,
  }) as Item

const byTest = (name: string) => wrapper.find(`[data-test=${name}]`)
const pictureCalls = () => calls.filter((c) => c.path.startsWith('/api/pictures/'))

describe('picture card', () => {
  // On a busy machine this takes longer than vitest's default of 5 s.
  it('picture card states', { timeout: 15_000 }, async () => {
    await openS1([u(), pic({ ok: null, output: null, picture: { id: null, path: 'C:\\d\\flow.html', title: 'Flow' } })], {
      state: 'running',
    })
    expect(byTest('tool').attributes('data-state')).toBe('running')
    expect(wrapper.find('[aria-label=Running]').exists()).toBe(true)
    expect(byTest('tool').text()).toContain('Show picture')
    expect(byTest('picture-card').exists()).toBe(false)
    expect(pictureCalls()).toEqual([])
    wrapper.unmount()

    calls.length = 0
    answer(`GET /api/pictures/${ID}`, 'pending')
    await openS1([u(), pic()])
    expect(pictureCalls().map((c) => `${c.method} ${c.path}`)).toEqual([`GET /api/pictures/${ID}`])
    expect(byTest('picture-card').exists()).toBe(true)
    expect(byTest('picture-placeholder').exists()).toBe(true)
    expect(byTest('picture-title').text()).toBe('Flow')
    expect(byTest('picture-frame').exists()).toBe(false)
    expect(byTest('picture-enlarge').exists()).toBe(false)
    wrapper.unmount()

    await openS1([u(), pic({ ok: false, output: 'File not found: x.html', picture: { id: null, path: 'C:\\d\\x.html', title: null } })])
    expect(byTest('tool').attributes('data-state')).toBe('failed')
    expect(byTest('tool-status').text()).toBe('Failed')
    expect(byTest('tool-body').text()).toContain('File not found: x.html')
    expect(byTest('picture-card').exists()).toBe(false)
    expect(byTest('picture-enlarge').exists()).toBe(false)
    expect(byTest('picture-open').exists()).toBe(false)
    wrapper.unmount()

    calls.length = 0
    await openS1([u(), pic({ output: 'Shown in the conversation.', picture: { id: null, path: 'C:\\d\\flow.html', title: 'Flow' } })])
    expect(byTest('tool').attributes('data-state')).toBe('done')
    expect(byTest('tool').text()).toContain('Show picture')
    expect(byTest('picture-card').exists()).toBe(false)
    expect(pictureCalls()).toEqual([])
    wrapper.unmount()

    answer(`GET /api/pictures/${ID}`, error(400, 'BAD_REQUEST', 'Bad id.'))
    await openS1([u(), pic()])
    expect(byTest('tool').attributes('data-state')).toBe('failed')
    expect(byTest('tool-body').text()).toContain('Bad id.')
    expect(byTest('picture-enlarge').exists()).toBe(false)
    expect(byTest('picture-open').exists()).toBe(false)
    expect(byTest('picture-frame').exists()).toBe(false)
    wrapper.unmount()

    answer(`GET /api/pictures/${ID}`, 'network-error')
    await openS1([u(), pic()])
    expect(byTest('picture-placeholder').exists()).toBe(true)
    expect(byTest('picture-frame').exists()).toBe(false)
    expect(byTest('tool').exists()).toBe(false)
    expect(wrapper.text()).not.toContain("Can't reach")
  })

  it('an expired picture says so', async () => {
    answer(`GET /api/pictures/${ID}`, error(404, 'NOT_FOUND', 'Not found.'))
    await openS1([u(), pic()])
    const expired = byTest('picture-expired')
    expect(expired.exists()).toBe(true)
    expect(expired.text()).toContain('Picture expired')
    expect(expired.text()).toContain('C:\\d\\flow.html')
    expect(wrapper.find('iframe').exists()).toBe(false)
    expect(byTest('picture-placeholder').exists()).toBe(false)
    expect(byTest('picture-enlarge').exists()).toBe(false)
    expect(byTest('picture-open').exists()).toBe(false)
  })

  it('a picture that is there gets a sandboxed frame', async () => {
    answer(`GET /api/pictures/${ID}`, { status: 200, body: { id: ID } })
    await openS1([u(), pic()])
    const frame = byTest('picture-frame')
    expect(frame.element.tagName).toBe('IFRAME')
    expect(frame.attributes('sandbox')).toBe('allow-scripts')
    expect(frame.attributes('referrerpolicy')).toBe('no-referrer')
    expect(frame.attributes('title')).toBe('Flow')
    expect(frame.attributes('src')).toMatch(new RegExp(`^/api/pictures/${ID}/view\\?t=[A-Za-z0-9]{32}$`))
    expect(byTest('picture-enlarge').text()).toBe('Enlarge')
    const link = byTest('picture-open')
    expect(link.text()).toBe('Open in new tab')
    expect(link.attributes('href')).toBe(`/api/pictures/${ID}/view`)
    expect(link.attributes('target')).toBe('_blank')
    expect(link.attributes('rel')).toBe('noopener noreferrer')
  })
})

describe('picture card on a phone', () => {
  const PASS = '5d0c'.padEnd(32, '1')
  const PAGE = `/api/pictures/${ID}/view`
  const AGAIN = 'Tap Open in new tab again.'
  const passed = (pass = PASS) => ({ status: 200, body: { pass, expiresIn: 120 } })
  const there = { status: 200, body: { id: ID } }

  let opened: string[]
  let tab: { opener: unknown } | null
  const windowOpen = vi.spyOn(window, 'open')

  beforeEach(() => {
    setTouchPrimary(true)
    opened = []
    tab = { opener: window }
    windowOpen.mockImplementation((...args) => {
      opened.push(String(args[0]))
      expect(args.slice(1)).toEqual(['_blank'])
      return tab as Window | null
    })
    answer(`GET /api/pictures/${ID}`, there)
    answer('POST /api/view-pass', passed())
  })

  afterEach(() => {
    vi.useRealTimers()
    windowOpen.mockReset()
  })

  const openButton = () => byTest('picture-open')
  const note = () => byTest('picture-open-note')
  const made = () =>
    calls
      .filter((c) => c.path.includes('/pictures/') || c.path.endsWith('/view-pass'))
      .map((c) => `${c.method} ${c.path}`)
  const ONE_ROUND = [`GET /api/pictures/${ID}`, 'POST /api/view-pass']

  async function showPicture() {
    await openS1([u(), pic()])
    calls.length = 0
  }

  async function press() {
    ;(openButton().element as HTMLElement).focus()
    await openButton().trigger('click')
    await settle()
  }

  async function openRemote() {
    const box = {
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
    const at = '/api/machines/a/api'
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/machines', { status: 200, body: { machines: [box], configHosts: [] } })
    answer('GET /api/launches', { status: 200, body: { owners: [] } })
    answer(`GET ${at}/agents`, { status: 200, body: { agents: [agent] } })
    answer(`GET ${at}/sessions`, {
      status: 200,
      body: { sessions: [sessionOf('S1')], seq: 0, run: 'Ra' },
    })
    answer(`GET ${at}/sessions/S1/items`, {
      status: 200,
      body: {
        items: [u(), pic()],
        unavailable: false,
        session: sessionOf('S1'),
        pending: [],
        queued: [],
        turnRunning: false,
        seq: 5,
        model: null,
        mode: null,
        models: [],
        modes: [],
      },
    })
    answer(`GET ${at}/pictures/${ID}`, there)
    await open('/m/a/sessions/S1')
    lastSocket().serverOpen()
    const data = { run: 'R', machines: { a: 'Ra' } }
    lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data })
    await settle()
    calls.length = 0
  }

  it.each([
    ['this machine', showPicture, ''],
    ['another machine', openRemote, '/api/machines/a'],
  ])('on a phone a pass comes before the page: %s', async (_, show, prefix) => {
    await show()
    expect(openButton().element.tagName).toBe('BUTTON')
    expect(openButton().text()).toBe('Open in new tab')
    const pass = later()
    answer('POST /api/view-pass', pass.reply)
    await press()
    expect(made()).toEqual([`GET ${prefix}/api/pictures/${ID}`, 'POST /api/view-pass'])
    expect(JSON.parse(calls.at(-1)!.body!)).toEqual({ path: `${prefix}${PAGE}` })
    expect(opened).toEqual([])

    pass.give(passed())
    await settle()
    expect(opened).toEqual([`${prefix}${PAGE}?pass=${PASS}`])
    expect(tab!.opener).toBeNull()
    expect(note().exists()).toBe(false)
  })

  it('on a phone one press opens one page', async () => {
    await showPicture()
    const pass = later()
    answer('POST /api/view-pass', pass.reply)
    await press()
    expect(openButton().attributes('disabled')).toBeDefined()
    openButton().element.dispatchEvent(new MouseEvent('click'))
    await press()
    pass.give(passed())
    await settle()
    expect(made()).toEqual(ONE_ROUND)
    expect(opened).toHaveLength(1)
    expect(openButton().attributes('disabled')).toBeUndefined()
  })

  it('on a phone no page opens once the card is gone', async () => {
    await showPicture()
    const pass = later()
    answer('POST /api/view-pass', pass.reply)
    await press()
    wrapper.unmount()
    pass.give(passed())
    await flushPromises()
    expect(opened).toEqual([])
  })

  it('on a phone an expired picture says so', async () => {
    await showPicture()
    answer(`GET /api/pictures/${ID}`, error(404, 'NOT_FOUND', 'Not found.'))
    await press()
    expect(byTest('picture-expired').text()).toContain('Picture expired')
    expect(openButton().exists()).toBe(false)
    expect(made()).toEqual([`GET /api/pictures/${ID}`])
    expect(opened).toEqual([])
  })

  it('on a phone a blocked page opens on the next press', async () => {
    await showPicture()
    vi.useFakeTimers({ toFake: ['Date'] })
    tab = null
    await press()
    expect(opened).toEqual([`${PAGE}?pass=${PASS}`])
    expect(note().text()).toBe(AGAIN)
    expect(note().attributes('role')).toBe('status')
    expect(document.activeElement).toBe(openButton().element)

    vi.setSystemTime(Date.now() + 99_000)
    calls.length = 0
    tab = { opener: window }
    void openButton().trigger('click')
    expect(opened).toEqual([`${PAGE}?pass=${PASS}`, `${PAGE}?pass=${PASS}`])
    await settle()
    expect(made()).toEqual([])
    expect(tab.opener).toBeNull()
    expect(note().exists()).toBe(false)
    expect(document.activeElement).toBe(openButton().element)

    tab = null
    await press()
    expect(note().text()).toBe(AGAIN)
    vi.setSystemTime(Date.now() + 101_000)
    calls.length = 0
    opened = []
    tab = { opener: window }
    const fresh = 'f'.repeat(32)
    answer('POST /api/view-pass', passed(fresh))
    await press()
    expect(made()).toEqual(ONE_ROUND)
    expect(opened).toEqual([`${PAGE}?pass=${fresh}`])
    expect(note().exists()).toBe(false)
  })

  it('on a phone a failure is said in the card', async () => {
    await showPicture()
    const phase = hub.phase
    const pictureRoute = `GET /api/pictures/${ID}`
    const passRoute = 'POST /api/view-pass'
    for (const [route, reply, said] of [
      [pictureRoute, error(400, 'BAD_REQUEST', 'Bad id.'), 'Bad id.'],
      [pictureRoute, 'network-error', texts.unreachable],
      [pictureRoute, error(500, 'INTERNAL', 'Something went wrong.'), texts.unreachable],
      [passRoute, error(400, 'BAD_REQUEST', 'This path does not take a pass.'), 'This path does not take a pass.'],
      [passRoute, error(500, 'INTERNAL', 'Something went wrong.'), 'Something went wrong.'],
      [passRoute, 'network-error', texts.unreachable],
    ] as const) {
      answer(pictureRoute, there)
      answer(passRoute, passed())
      answer(route, reply)
      await press()
      expect(note().text()).toBe(said)
      expect(opened).toEqual([])
      expect(hub.phase).toBe(phase)
      expect(openButton().attributes('disabled')).toBeUndefined()
      expect(document.activeElement).toBe(openButton().element)
    }

    answer(passRoute, passed())
    await press()
    expect(opened).toHaveLength(1)
    expect(note().exists()).toBe(false)
  })
})

describe('a picture that takes long', () => {
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'performance'] })
  })
  afterEach(() => {
    vi.useRealTimers()
  })

  async function after(ms: number) {
    vi.advanceTimersByTime(ms)
    await nextTick()
  }

  async function loadAndAnswer(frame: HTMLIFrameElement) {
    const token = new URL(frame.getAttribute('src')!, 'http://hub.test').searchParams.get('t')
    frame.dispatchEvent(new Event('load'))
    window.dispatchEvent(
      new MessageEvent('message', {
        data: { type: 'alweice-picture', ready: token },
        source: frame.contentWindow,
      }),
    )
    await settle()
  }

  it('a slow picture says it is loading', async () => {
    answer(`GET /api/pictures/${ID}`, { status: 200, body: { id: ID } })
    await openS1([u(), pic()])
    await after(999)
    expect(byTest('picture-placeholder').exists()).toBe(true)
    expect(byTest('picture-loading').exists()).toBe(false)
    await after(1)
    expect(byTest('picture-loading').text()).toBe('Loading…')
    expect(byTest('picture-loading').element.closest('[aria-hidden=true]')).toBeNull()
    expect(byTest('picture-placeholder').element.parentElement!.style.height).toBe('160px')
    await loadAndAnswer(byTest('picture-frame').element as HTMLIFrameElement)
    expect(byTest('picture-placeholder').exists()).toBe(false)
    expect(byTest('picture-loading').exists()).toBe(false)
  })

  it('an enlarged picture says it is loading', async () => {
    answer(`GET /api/pictures/${ID}`, { status: 200, body: { id: ID } })
    await openS1([u(), pic()])
    await loadAndAnswer(byTest('picture-frame').element as HTMLIFrameElement)
    await byTest('picture-enlarge').trigger('click')
    const enlarged = () => wrapper.get('[data-test=picture-enlarged]')
    const loading = () => enlarged().find('[data-test=picture-loading]')
    await after(999)
    expect(loading().exists()).toBe(false)
    await after(1)
    expect(loading().text()).toBe('Loading…')
    await loadAndAnswer(enlarged().get('iframe').element as HTMLIFrameElement)
    expect(loading().exists()).toBe(false)
  })
})
