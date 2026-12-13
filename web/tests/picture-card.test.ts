// A picture an agent showed (PRD-24), as its card says what it is: running, failed or without an
// id it is a tool card; while its copy is checked it is a blank placeholder; a copy gone says so
// with the file's path; a check that failed shows the core's message.
import { beforeEach, describe, expect, it } from 'vitest'
import type { Item, Session } from '../src/api'
import { sessionsState } from '../src/sessions'
import {
  answer,
  calls,
  error,
  lastSocket,
  open,
  sessionOf,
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

/** Signed in with S1 open (ended unless `session` says otherwise) showing `items`. */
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
/** A picture card: shown with an id unless `over` says otherwise. */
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
  // Mounts the whole app six times; each mount's first flushPromises is 100-400 ms of
  // synchronous rendering, with no wait to shorten. About 2 s on a quiet machine, now and then
  // over vitest's default 5 s on a busy one (5.3 s seen), hence its own limit.
  it('picture card states', { timeout: 15_000 }, async () => {
    // Running: the tool card's Running mark, no picture yet.
    await openS1([u(), pic({ ok: null, output: null, picture: { id: null, path: 'C:\\d\\flow.html', title: 'Flow' } })], {
      state: 'running',
    })
    expect(byTest('tool').attributes('data-state')).toBe('running')
    expect(wrapper.find('[aria-label=Running]').exists()).toBe(true)
    expect(byTest('tool').text()).toContain('Show picture')
    expect(byTest('picture-card').exists()).toBe(false)
    expect(pictureCalls()).toEqual([])
    wrapper.unmount()

    // Shown, its copy being checked: a blank placeholder.
    calls.length = 0
    answer(`GET /api/pictures/${ID}`, 'pending')
    await openS1([u(), pic()])
    expect(pictureCalls().map((c) => `${c.method} ${c.path}`)).toEqual([`GET /api/pictures/${ID}`])
    expect(byTest('picture-card').exists()).toBe(true)
    expect(byTest('picture-placeholder').exists()).toBe(true)
    expect(byTest('picture-placeholder').text()).toBe('')
    expect(byTest('picture-placeholder').element.children).toHaveLength(0)
    expect(byTest('picture-title').text()).toBe('Flow')
    expect(byTest('picture-frame').exists()).toBe(false)
    expect(byTest('picture-enlarge').exists()).toBe(false)
    wrapper.unmount()

    // Failed: the tool card's Failed and its reason, nothing to enlarge or open.
    await openS1([u(), pic({ ok: false, output: 'File not found: x.html', picture: { id: null, path: 'C:\\d\\x.html', title: null } })])
    expect(byTest('tool').attributes('data-state')).toBe('failed')
    expect(byTest('tool-status').text()).toBe('Failed')
    expect(byTest('tool-body').text()).toContain('File not found: x.html')
    expect(byTest('picture-card').exists()).toBe(false)
    expect(byTest('picture-enlarge').exists()).toBe(false)
    expect(byTest('picture-open').exists()).toBe(false)
    wrapper.unmount()

    // Succeeded without an id: a plain tool card.
    calls.length = 0
    await openS1([u(), pic({ output: 'Shown in the conversation.', picture: { id: null, path: 'C:\\d\\flow.html', title: 'Flow' } })])
    expect(byTest('tool').attributes('data-state')).toBe('done')
    expect(byTest('tool').text()).toContain('Show picture')
    expect(byTest('picture-card').exists()).toBe(false)
    expect(pictureCalls()).toEqual([])
    wrapper.unmount()

    // The check failed otherwise than 404: a failed line with the core's message.
    answer(`GET /api/pictures/${ID}`, error(400, 'BAD_REQUEST', 'Bad id.'))
    await openS1([u(), pic()])
    expect(byTest('tool').attributes('data-state')).toBe('failed')
    expect(byTest('tool-body').text()).toContain('Bad id.')
    expect(byTest('picture-enlarge').exists()).toBe(false)
    expect(byTest('picture-open').exists()).toBe(false)
    expect(byTest('picture-frame').exists()).toBe(false)
    wrapper.unmount()

    // The core not reached: the placeholder stays.
    answer(`GET /api/pictures/${ID}`, 'network-error')
    await openS1([u(), pic()])
    expect(byTest('picture-placeholder').exists()).toBe(true)
    expect(byTest('picture-placeholder').text()).toBe('')
    expect(byTest('picture-frame').exists()).toBe(false)
    expect(byTest('tool').exists()).toBe(false)
    // Not the app's "Can't reach".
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
