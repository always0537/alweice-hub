import { beforeEach, describe, expect, it } from 'vitest'
import type { Session } from '../src/api'
import { resetSession } from '../src/session'
import { resetSessions, sessionsState } from '../src/sessions'
import {
  answer,
  button,
  calls,
  error,
  open,
  router,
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
  sessionsState.tabs = []
})

const agentOf = (id = 'A1', over: Record<string, unknown> = {}) => ({
  id,
  name: 'work',
  kind: 'claude',
  kindName: 'Claude Code',
  isDefaultDir: true,
  dirPath: '/h/.claude',
  status: 'ok',
  hint: null,
  ...over,
})

/** Signed in, with one agent and these sessions on the list. */
function signedInWith(...sessions: Session[]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents: [agentOf()] } })
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  for (const s of sessions) answer(`GET /api/sessions/${s.id}/items`, 'pending')
}

/** Like reloading the page: the app forgets everything it held. */
function reload() {
  wrapper.unmount()
  resetSession()
  resetSessions()
}

const sidebar = () => wrapper.find('aside')
const tabTitles = () => wrapper.findAll('[data-test=tab-title]').map((t) => t.text())

describe('new session', () => {
  const agentsReply = {
    status: 200,
    body: {
      agents: [
        agentOf('A1'),
        agentOf('A2', { name: 'off', status: 'not_signed_in' }),
        agentOf('A3', { name: 'gone', status: 'cli_not_found' }),
      ],
    },
  }

  async function openDialog(...sessions: Session[]) {
    signedInWith(...sessions)
    answer('GET /api/agents', agentsReply)
    await open('/agents')
    await sidebar().find('[data-test=new-session]').trigger('click')
    await settle()
    return wrapper.find('[role=dialog]')
  }

  it('new session dialog', async () => {
    // A button at the top, and one in the empty state.
    signedInWith()
    await open('/agents')
    expect(sidebar().find('[data-test=new-session]').text()).toBe('New session')
    const none = sidebar().find('[data-test=no-sessions]')
    expect(none.findAll('button').map((b) => b.text())).toEqual([
      'Add existing session',
      'New session',
    ])
    await none.findAll('button')[1]!.trigger('click')
    await settle()
    expect(wrapper.find('[role=dialog] h2').text()).toBe('New session')
    await button('Cancel').trigger('click')
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    reload()

    const dialog = await openDialog(sessionOf('S1'))
    expect(dialog.find('h2').text()).toBe('New session')
    expect(dialog.find('#new-session-agent-label').text()).toBe('Agent')
    expect(dialog.find('label[for=new-session-folder]').text()).toBe('Working folder')
    expect(dialog.find('#new-session-folder').attributes('placeholder')).toBe('Absolute path')
    expect(dialog.find('label[for=new-session-text]').text()).toBe('First message')
    expect(wrapper.find('#new-session-agent').text()).toContain('work')
    await wrapper.find('#new-session-agent').trigger('keydown', { key: 'ArrowDown' })
    await settle()
    const options = wrapper.findAll('[role=option]')
    expect(options.map((o) => o.text())).toEqual([
      'work',
      'off (Not signed in)',
      'gone (CLI not found)',
    ])
    expect(options.map((o) => o.attributes('aria-disabled'))).toEqual([undefined, 'true', 'true'])
    await wrapper.find('[role=listbox]').trigger('keydown', { key: 'Escape' })
    await settle()

    // Start only with a first message that is more than white space.
    const start = () => wrapper.find('[data-test=start-session]')
    expect(start().text()).toBe('Start')
    expect(start().attributes('disabled')).toBeDefined()
    await wrapper.find('#new-session-text').setValue('  \n ')
    expect(start().attributes('disabled')).toBeDefined()
    await wrapper.find('#new-session-text').setValue(' hi ')
    expect(start().attributes('disabled')).toBeUndefined()
    reload()

    // No agent can be used: say so, with the way to the agent page.
    signedInWith()
    answer('GET /api/agents', {
      status: 200,
      body: { agents: [agentOf('A2', { name: 'off', status: 'not_signed_in' })] },
    })
    await open('/agents')
    await sidebar().find('[data-test=new-session]').trigger('click')
    await settle()
    const empty = wrapper.find('[data-test=no-available-agents]')
    expect(empty.text()).toContain('No available agents.')
    expect(empty.find('a').attributes('href')).toBe('/agents')
    expect(empty.find('a').text()).toBe('Agents')
    expect(wrapper.find('[data-test=start-session]').exists()).toBe(false)
  })

  it('new session start and failure', async () => {
    answer(
      'POST /api/sessions',
      error(400, 'CWD_NOT_FOUND', "D:\\nope doesn't exist or isn't a folder."),
      error(502, 'AGENT_START_FAILED', 'claude exited: boom'),
      'pending',
    )
    await openDialog(sessionOf('S1'))
    await wrapper.find('#new-session-folder').setValue('D:\\nope')
    await wrapper.find('#new-session-text').setValue('hello\nthere')
    const start = () => wrapper.find('[data-test=start-session]')
    const failed = () => wrapper.find('[data-test=start-error]').text()

    await wrapper.find('[data-test=new-session-form]').trigger('submit')
    await settle()
    expect(failed()).toBe("Couldn't start: D:\\nope doesn't exist or isn't a folder.")
    const post = calls.filter((c) => c.method === 'POST' && c.path === '/api/sessions')
    expect(JSON.parse(post[0]!.body!)).toEqual({ agentId: 'A1', cwd: 'D:\\nope', text: 'hello\nthere' })
    // What was typed stays.
    expect(wrapper.find('#new-session-agent').text()).toContain('work')
    expect((wrapper.find('#new-session-folder').element as HTMLInputElement).value).toBe('D:\\nope')
    expect((wrapper.find('#new-session-text').element as HTMLTextAreaElement).value).toBe(
      'hello\nthere',
    )

    await start().trigger('click')
    await settle()
    expect(failed()).toBe("Couldn't start: claude exited: boom")

    // Waiting for the core: disabled, so it is not sent twice.
    await wrapper.find('[data-test=new-session-form]').trigger('submit')
    await settle()
    expect(start().text()).toBe('Starting…')
    expect(start().attributes('disabled')).toBeDefined()
    await wrapper.find('[data-test=new-session-form]').trigger('submit')
    await settle()
    expect(calls.filter((c) => c.method === 'POST' && c.path === '/api/sessions')).toHaveLength(3)
    reload()

    // Started: on the list, opened in a tab.
    answer(
      'POST /api/sessions',
      { status: 201, body: sessionOf('S9', { title: 'hello', state: 'running', updatedAt: 1 }) },
    )
    answer('GET /api/sessions/S9/items', 'pending')
    await openDialog(sessionOf('S1'))
    await wrapper.find('#new-session-folder').setValue('/w')
    await wrapper.find('#new-session-text').setValue('hello')
    await wrapper.find('[data-test=new-session-form]').trigger('submit')
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    expect(
      sidebar()
        .findAll('[data-test=session-title]')
        .map((t) => t.text()),
    ).toEqual(['hello', 'Title S1'])
    expect(router.currentRoute.value.path).toBe('/sessions/S9')
    expect(tabTitles()).toEqual(['hello'])
  })
})

describe('sidebar', () => {
  it('sidebar marks waiting and ended sessions', async () => {
    signedInWith(
      sessionOf('S1', { state: 'running' }),
      sessionOf('S2', { state: 'waiting' }),
      sessionOf('S3', { state: 'ended' }),
    )
    await open('/agents')
    const rows = sidebar().findAll('[data-test=session]')
    expect(rows.map((r) => r.find('[data-test=session-waiting]').exists())).toEqual([
      false,
      true,
      false,
    ])
    expect(rows[1]!.find('[data-test=session-waiting]').text()).toBe('Waiting')
    expect(rows.map((r) => r.attributes('data-state') === 'ended')).toEqual([false, false, true])
  })
})
