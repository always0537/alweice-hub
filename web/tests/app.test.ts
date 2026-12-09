import { beforeEach, describe, expect, it } from 'vitest'
import type { Session } from '../src/api'
import { resetSession } from '../src/session'
import { resetSessions } from '../src/sessions'
import { closeDialog, setDrawer } from '../src/ui'
import {
  answer,
  button,
  calls,
  error,
  lastSocket,
  later,
  open,
  router,
  sessionOf,
  settle,
  signIn,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import { texts } from '../src/texts'

useFakeCore()

describe('loading', () => {
  it('shows Loading… while the state is on its way', async () => {
    answer('GET /api/auth/state', 'pending')
    await open('/agents')
    expect(wrapper.text()).toContain(texts.loading)
    expect(wrapper.find('form').exists()).toBe(false)
  })
})

describe('no password', () => {
  it('only shows how to set one', async () => {
    answer('GET /api/auth/state', state(false, false))
    await open('/agents')
    expect(router.currentRoute.value.path).toBe('/login')
    expect(wrapper.text()).toContain(
      'Set a password first: run alweice-hub password set in a terminal.',
    )
    expect(wrapper.find('form').exists()).toBe(false)
  })

  it('switches to that text when login answers NO_PASSWORD', async () => {
    answer('GET /api/auth/state', state(true, false))
    answer(
      'POST /api/auth/login',
      error(403, 'NO_PASSWORD', 'Set a password first: run alweice-hub password set in a terminal.'),
    )
    await open('/login')
    await signIn('whatever1')
    expect(wrapper.find('[data-test=no-password]').exists()).toBe(true)
    expect(wrapper.find('form').exists()).toBe(false)
  })
})

describe('login form', () => {
  it('has a Password field and a Sign in button', async () => {
    answer('GET /api/auth/state', state(true, false))
    await open('/login')
    expect(wrapper.find('label[for=password]').text()).toBe('Password')
    expect(wrapper.find('input#password').attributes('type')).toBe('password')
    expect(wrapper.find('button[type=submit]').text()).toBe('Sign in')
    expect(wrapper.text()).not.toContain(texts.signedOut)
  })

  it('shows Wrong password. from the core', async () => {
    answer('GET /api/auth/state', state(true, false))
    answer('POST /api/auth/login', error(401, 'WRONG_PASSWORD', 'Wrong password.'))
    await open('/login')
    await signIn('not it')
    expect(wrapper.find('[data-test=login-error]').text()).toBe('Wrong password.')
    expect(router.currentRoute.value.path).toBe('/login')
    expect(wrapper.text()).not.toContain(texts.signedOut)
  })

  it('shows the lock message from the core', async () => {
    answer('GET /api/auth/state', state(true, false))
    answer(
      'POST /api/auth/login',
      error(429, 'TOO_MANY_ATTEMPTS', 'Too many attempts. Try again in a minute.'),
    )
    await open('/login')
    await signIn('not it')
    expect(wrapper.find('[data-test=login-error]').text()).toBe(
      'Too many attempts. Try again in a minute.',
    )
  })

  it('signs in with a JSON POST and lands on the conversations', async () => {
    answer('GET /api/auth/state', state(true, false), state(true, true))
    answer('POST /api/auth/login', { status: 204 })
    await open('/login')
    await signIn('the password')
    const post = calls.find((c) => c.method === 'POST')!
    expect(post.path).toBe('/api/auth/login')
    expect(post.headers['Content-Type']).toBe('application/json')
    expect(JSON.parse(post.body!)).toEqual({ password: 'the password' })
    // PRD-07: the conversations, no longer the agent page.
    expect(router.currentRoute.value.path).toBe('/')
    expect(wrapper.find('[data-test=sidebar]').exists()).toBe(true)
    expect(wrapper.find('[data-test=empty-title]').text()).toBe('No agents registered yet')
  })
})

describe('signed in', () => {
  it('/ shows the empty state, the sidebar and Sign out', async () => {
    answer('GET /api/auth/state', state(true, true))
    await open('/')
    expect(router.currentRoute.value.path).toBe('/')
    expect(wrapper.find('[data-test=empty]').exists()).toBe(true)
    expect(wrapper.get('[data-test=sign-out]').attributes('aria-label')).toBe('Sign out')
  })

  it('/login goes to /', async () => {
    answer('GET /api/auth/state', state(true, true))
    await open('/login')
    expect(router.currentRoute.value.path).toBe('/')
  })

  it('Sign out calls logout as JSON and returns to /login without a notice', async () => {
    answer('GET /api/auth/state', state(true, true))
    answer('POST /api/auth/logout', { status: 204 })
    await open('/agents')
    await button('Sign out').trigger('click')
    await settle()
    const post = calls.find((c) => c.method === 'POST')!
    expect(post.path).toBe('/api/auth/logout')
    expect(post.headers['Content-Type']).toBe('application/json')
    expect(router.currentRoute.value.path).toBe('/login')
    expect(wrapper.find('form').exists()).toBe(true)
    expect(wrapper.text()).not.toContain(texts.signedOut)
  })
})

describe('signed out by the core', () => {
  it('a 401 returns to /login with the notice', async () => {
    answer('GET /api/auth/state', state(true, true))
    answer('POST /api/auth/logout', error(401, 'UNAUTHORIZED', 'Sign in first.'))
    await open('/agents')
    await button('Sign out').trigger('click')
    await settle()
    expect(router.currentRoute.value.path).toBe('/login')
    expect(wrapper.find('[data-test=signed-out]').text()).toBe('Signed out. Please sign in again.')
  })

  it('signedIn:false on /agents goes to /login without the notice', async () => {
    answer('GET /api/auth/state', state(true, false))
    await open('/agents')
    expect(router.currentRoute.value.path).toBe('/login')
    expect(wrapper.find('form').exists()).toBe(true)
    expect(wrapper.text()).not.toContain(texts.signedOut)
  })
})

describe('the core cannot be reached', () => {
  it('shows the message with Retry, and Retry asks again', async () => {
    answer('GET /api/auth/state', 'network-error', state(true, false))
    await open('/agents')
    expect(wrapper.text()).toContain(
      "Can't reach Alweice Hub. Is it running? Start it with alweice-hub start.",
    )
    const retry = wrapper.find('button')
    expect(retry.text()).toBe('Retry')
    await retry.trigger('click')
    await settle()
    expect(calls.filter((c) => c.path === '/api/auth/state')).toHaveLength(2)
    expect(wrapper.find('form').exists()).toBe(true)
  })

  it('treats a 5xx the same way', async () => {
    answer(
      'GET /api/auth/state',
      error(500, 'INTERNAL', 'Something went wrong; see logs/core.log.'),
    )
    await open('/login')
    expect(wrapper.find('[data-test=unreachable]').exists()).toBe(true)
  })

  it('when signing out fails to connect', async () => {
    answer('GET /api/auth/state', state(true, true))
    answer('POST /api/auth/logout', 'network-error')
    await open('/agents')
    await button('Sign out').trigger('click')
    await settle()
    expect(wrapper.find('[data-test=unreachable]').exists()).toBe(true)
  })
})

describe('version mismatch', () => {
  it('does not offer to sign in', async () => {
    answer('GET /api/auth/state', state(true, false, 2))
    await open('/login')
    expect(wrapper.text()).toContain(
      "This web app doesn't match the running core. Rebuild or reinstall so they are the same version.",
    )
    expect(wrapper.find('form').exists()).toBe(false)
  })
})

describe('agent page', () => {
  const agent = (over: Record<string, unknown> = {}) => ({
    id: 'A1',
    name: 'work',
    kind: 'claude',
    kindName: 'Claude Code',
    isDefaultDir: true,
    dirPath: '/h/.claude',
    status: 'ok',
    hint: null,
    ...over,
  })
  const agentsReply = (...agents: unknown[]) => ({ status: 200, body: { agents } })

  async function openAgents() {
    answer('GET /api/auth/state', state(true, true))
    await open('/agents')
  }

  it('shows Loading… while the list and the scan are on their way', async () => {
    answer('GET /api/agents', 'pending')
    answer('GET /api/agents/scan', 'pending')
    await openAgents()
    expect(wrapper.find('[data-test=list-loading]').text()).toBe(texts.loading)
    expect(wrapper.find('[data-test=scan-loading]').text()).toBe(texts.loading)
  })

  it('an empty list says so and offers Add agent', async () => {
    await openAgents()
    const empty = wrapper.find('[data-test=empty]')
    expect(empty.text()).toContain('No agents yet. Add one to start.')
    expect(empty.find('button').text()).toBe('Add agent')
  })

  it('a scan that finds nothing says what to install', async () => {
    await openAgents()
    expect(wrapper.find('[data-test=no-cli]').text()).toBe(
      'No supported CLI found. Install Claude Code or Antigravity CLI, then scan again.',
    )
  })

  it('lists found CLIs with their versions, unknown when missing', async () => {
    answer('GET /api/agents/scan', {
      status: 200,
      body: {
        clis: [
          { kind: 'claude', kindName: 'Claude Code', path: '/bin/claude', version: '2.1.337' },
          { kind: 'agy', kindName: 'Antigravity CLI', path: '/bin/agy', version: null },
        ],
        candidates: [],
      },
    })
    await openAgents()
    const clis = wrapper.findAll('[data-test=cli]').map((c) => c.text())
    expect(clis[0]).toContain('Claude Code')
    expect(clis[0]).toContain('/bin/claude')
    expect(clis[0]).toContain('2.1.337')
    expect(clis[1]).toContain('unknown version')
  })

  it('Scan again asks again', async () => {
    await openAgents()
    const again = wrapper.findAll('button').find((b) => b.text() === 'Scan again')!
    await again.trigger('click')
    await settle()
    expect(calls.filter((c) => c.path === '/api/agents/scan')).toHaveLength(2)
  })

  it('shows the four statuses and the hint of each that is not ready', async () => {
    answer(
      'GET /api/agents',
      agentsReply(
        agent(),
        agent({
          id: 'A2',
          name: 'person',
          isDefaultDir: false,
          dirPath: '/h/.claude-person',
          status: 'not_signed_in',
          hint: 'Run claude with CLAUDE_CONFIG_DIR=/h/.claude-person to sign in',
        }),
        agent({
          id: 'A3',
          name: 'gone cli',
          status: 'cli_not_found',
          hint: 'claude not found on PATH. Install it, then refresh.',
        }),
        agent({
          id: 'A4',
          name: 'gone dir',
          isDefaultDir: false,
          dirPath: '/x',
          status: 'dir_missing',
          hint: '/x no longer exists. Restore it, or remove this agent.',
        }),
      ),
    )
    await openAgents()
    const headers = wrapper.findAll('th').map((h) => h.text())
    expect(headers.slice(0, 4)).toEqual(['Name', 'Type', 'Folder', 'Status'])
    const rows = wrapper.findAll('[data-test=agent]')
    const status = rows.map((r) => r.find('[data-test=status]').text())
    expect(status).toEqual(['Ready', 'Not signed in', 'CLI not found', 'Folder missing'])
    const hints = rows.map((r) => r.find('[data-test=hint]'))
    expect(hints[0]!.exists()).toBe(false)
    expect(hints[1]!.text()).toBe('Run claude with CLAUDE_CONFIG_DIR=/h/.claude-person to sign in')
    expect(hints[2]!.text()).toBe('claude not found on PATH. Install it, then refresh.')
    expect(hints[3]!.text()).toBe('/x no longer exists. Restore it, or remove this agent.')
    expect(rows[0]!.find('[data-test=folder]').text()).toBe('/h/.claude (default)')
    expect(rows[1]!.find('[data-test=folder]').text()).toBe('/h/.claude-person')
    expect(rows[0]!.text()).toContain('Claude Code')
  })

  it('an API error shows the message with Retry', async () => {
    // The first answer goes to the sidebar.
    answer(
      'GET /api/agents',
      agentsReply(agent()),
      error(404, 'NOT_FOUND', 'Not found.'),
      agentsReply(agent()),
    )
    await openAgents()
    const failed = wrapper.find('[data-test=list-failed]')
    expect(failed.text()).toContain("Can't reach Alweice Hub. Is it running? Start it with alweice-hub start.")
    await failed.find('button').trigger('click')
    await settle()
    expect(wrapper.findAll('[data-test=agent]')).toHaveLength(1)
  })

  it('a stopped core shows the message with Retry', async () => {
    answer('GET /api/agents', 'network-error')
    await openAgents()
    expect(wrapper.find('[data-test=unreachable]').text()).toContain(
      "Can't reach Alweice Hub. Is it running? Start it with alweice-hub start.",
    )
    expect(wrapper.find('[data-test=unreachable] button').text()).toBe('Retry')
  })

  it('Refresh lists again', async () => {
    answer('GET /api/agents', agentsReply(), agentsReply(), agentsReply(agent()))
    await openAgents()
    const refresh = wrapper.findAll('button').find((b) => b.text() === 'Refresh')!
    await refresh.trigger('click')
    await settle()
    expect(wrapper.findAll('[data-test=agent]')).toHaveLength(1)
  })

  it('remove asks first with the folder, then removes', async () => {
    answer('GET /api/agents', agentsReply(agent()), agentsReply(agent()), agentsReply())
    answer('DELETE /api/agents/A1', { status: 204 })
    await openAgents()
    const remove = wrapper.findAll('button').find((b) => b.text() === 'Remove')!
    await remove.trigger('click')
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(true)
    expect(wrapper.find('[data-test=remove-text]').text()).toBe(
      'Remove "work"? This only removes it from Alweice Hub; files in /h/.claude are not touched.',
    )
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false)
    await wrapper.find('[data-test=confirm-remove]').trigger('click')
    await settle()
    const del = calls.find((c) => c.method === 'DELETE')!
    expect(del.headers['Content-Type']).toBe('application/json')
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    expect(wrapper.find('[data-test=empty]').exists()).toBe(true)
  })

  it('Escape or Cancel closes the remove dialog without removing', async () => {
    answer('GET /api/agents', agentsReply(agent()))
    await openAgents()
    const remove = wrapper.findAll('button').find((b) => b.text() === 'Remove')!
    await remove.trigger('click')
    await settle()
    await wrapper.find('[role=dialog]').trigger('keydown', { key: 'Escape' })
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false)
  })

  it('renames in the row and shows the core message on failure', async () => {
    answer(
      'GET /api/agents',
      agentsReply(agent()),
      agentsReply(agent()),
      agentsReply(agent({ name: 'job' })),
    )
    answer(
      'PATCH /api/agents/A1',
      error(409, 'DUPLICATE_NAME', 'An agent named "x" already exists.'),
      { status: 200, body: agent({ name: 'job' }) },
    )
    await openAgents()
    const rename = wrapper.findAll('button').find((b) => b.text() === 'Rename')!
    await rename.trigger('click')
    await settle()
    const input = wrapper.find('[data-test=rename-input]')
    await input.setValue('x')
    await input.trigger('submit')
    await settle()
    expect(wrapper.find('[data-test=rename-error]').text()).toBe(
      'An agent named "x" already exists.',
    )
    await wrapper.find('[data-test=rename-input]').setValue('job')
    await wrapper.find('[data-test=rename-input]').trigger('submit')
    await settle()
    const patches = calls.filter((c) => c.method === 'PATCH')
    expect(JSON.parse(patches[1]!.body!)).toEqual({ name: 'job' })
    expect(wrapper.find('[data-test=name]').text()).toBe('job')
  })

  async function openAddDialog() {
    await openAgents()
    await wrapper.find('[data-test=add-agent]').trigger('click')
    await settle()
  }

  it('adds with the default folder when Folder is empty', async () => {
    answer('POST /api/agents', { status: 201, body: agent() })
    await openAddDialog()
    const dialog = wrapper.find('[role=dialog]')
    expect(dialog.find('#add-type').text()).toContain('Claude Code')
    expect(dialog.find('#add-folder').attributes('placeholder')).toBe('Default folder')
    await dialog.find('#add-name').setValue('work')
    await dialog.find('form').trigger('submit')
    await settle()
    const post = calls.find((c) => c.method === 'POST')!
    expect(JSON.parse(post.body!)).toEqual({ kind: 'claude', dir: null, name: 'work' })
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
  })

  it('offers the scan candidates of the chosen type as folders', async () => {
    answer('GET /api/agents/scan', {
      status: 200,
      body: {
        clis: [],
        candidates: [
          { kind: 'agy', dir: null, label: '~/.gemini (default)' },
          { kind: 'claude', dir: null, label: '~/.claude (default)' },
          { kind: 'claude', dir: '/h/.claude-person', label: '~/.claude-person' },
        ],
      },
    })
    answer('POST /api/agents', { status: 201, body: agent() })
    await openAddDialog()
    const labels = wrapper.findAll('[data-test=suggestion]').map((s) => s.text())
    expect(labels).toEqual(['~/.claude (default)', '~/.claude-person'])
    await wrapper.findAll('[data-test=suggestion]')[1]!.trigger('click')
    expect((wrapper.find('#add-folder').element as HTMLInputElement).value).toBe(
      '/h/.claude-person',
    )
    await wrapper.find('#add-name').setValue('p')
    await wrapper.find('[data-test=add-form]').trigger('submit')
    await settle()
    const post = calls.find((c) => c.method === 'POST')!
    expect(JSON.parse(post.body!)).toEqual({ kind: 'claude', dir: '/h/.claude-person', name: 'p' })
  })

  it('a type without its own folders has no Folder field', async () => {
    answer('POST /api/agents', { status: 201, body: agent() })
    await openAddDialog()
    const type = wrapper.find('#add-type')
    await type.trigger('keydown', { key: 'ArrowDown' })
    await settle()
    const list = wrapper.find('[role=listbox]')
    expect(list.findAll('[role=option]').map((o) => o.text())).toEqual([
      'Claude Code',
      'Antigravity CLI',
    ])
    await list.trigger('keydown', { key: 'ArrowDown' })
    await list.trigger('keydown', { key: 'Enter' })
    await settle()
    expect(wrapper.find('[role=listbox]').exists()).toBe(false)
    expect(wrapper.find('#add-type').text()).toContain('Antigravity CLI')
    expect(wrapper.find('#add-folder').exists()).toBe(false)
    await wrapper.find('#add-name').setValue('g')
    await wrapper.find('[data-test=add-form]').trigger('submit')
    await settle()
    const post = calls.find((c) => c.method === 'POST')!
    expect(JSON.parse(post.body!)).toEqual({ kind: 'agy', dir: null, name: 'g' })
  })

  it('shows the core message next to the field it is about', async () => {
    answer(
      'POST /api/agents',
      error(400, 'DIR_NOT_FOUND', 'Folder not found: /nope'),
      error(409, 'DUPLICATE_NAME', 'An agent named "work" already exists.'),
    )
    await openAddDialog()
    await wrapper.find('#add-folder').setValue('/nope')
    await wrapper.find('#add-name').setValue('work')
    await wrapper.find('[data-test=add-form]').trigger('submit')
    await settle()
    expect(wrapper.find('[data-test=folder-error]').text()).toBe('Folder not found: /nope')
    await wrapper.find('[data-test=add-form]').trigger('submit')
    await settle()
    expect(wrapper.find('[data-test=folder-error]').exists()).toBe(false)
    expect(wrapper.find('[data-test=name-error]').text()).toBe(
      'An agent named "work" already exists.',
    )
    expect(wrapper.find('[role=dialog]').exists()).toBe(true)
  })
})

describe('agent page, second look', () => {
  const one = {
    id: 'A1',
    name: 'work',
    kind: 'claude',
    kindName: 'Claude Code',
    isDefaultDir: true,
    dirPath: '/h/.claude',
    status: 'ok',
    hint: null,
  }

  it('clicking the Type button again closes its list', async () => {
    answer('GET /api/auth/state', state(true, true))
    await open('/agents')
    await wrapper.find('[data-test=add-agent]').trigger('click')
    await settle()
    const type = wrapper.find('#add-type')
    await type.trigger('mousedown')
    await type.trigger('click')
    await settle()
    expect(wrapper.find('[role=listbox]').exists()).toBe(true)
    // A browser would move focus off the list on this mousedown (closing it before the click)
    // unless the mousedown is cancelled.
    const press = new MouseEvent('mousedown', { bubbles: true, cancelable: true })
    type.element.dispatchEvent(press)
    expect(press.defaultPrevented).toBe(true)
    await type.trigger('click')
    await settle()
    expect(wrapper.find('[role=listbox]').exists()).toBe(false)
  })

  it('removing an agent that is already gone closes the dialog and lists again', async () => {
    answer('GET /api/auth/state', state(true, true))
    // The first answer goes to the sidebar.
    answer('GET /api/agents', { status: 200, body: { agents: [one] } }, { status: 200, body: { agents: [one] } }, {
      status: 200,
      body: { agents: [] },
    })
    answer('DELETE /api/agents/A1', error(404, 'NOT_FOUND', 'Agent not found.'))
    await open('/agents')
    await wrapper.findAll('button').find((b) => b.text() === 'Remove')!.trigger('click')
    await settle()
    await wrapper.find('[data-test=confirm-remove]').trigger('click')
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    expect(wrapper.find('[data-test=empty]').exists()).toBe(true)
  })

  it('renaming an agent that is already gone lists again', async () => {
    answer('GET /api/auth/state', state(true, true))
    // The first answer goes to the sidebar.
    answer('GET /api/agents', { status: 200, body: { agents: [one] } }, { status: 200, body: { agents: [one] } }, {
      status: 200,
      body: { agents: [] },
    })
    answer('PATCH /api/agents/A1', error(404, 'NOT_FOUND', 'Agent not found.'))
    await open('/agents')
    await wrapper.findAll('button').find((b) => b.text() === 'Rename')!.trigger('click')
    await settle()
    await wrapper.find('[data-test=rename-input]').trigger('submit')
    await settle()
    expect(wrapper.find('[data-test=rename-input]').exists()).toBe(false)
    expect(wrapper.find('[data-test=empty]').exists()).toBe(true)
  })
})

describe('agent page, focus', () => {
  it('after a remove, focus is on Add agent rather than lost', async () => {
    answer('GET /api/auth/state', state(true, true))
    const listed = {
      status: 200,
      body: {
        agents: [
          {
            id: 'A1',
            name: 'work',
            kind: 'claude',
            kindName: 'Claude Code',
            isDefaultDir: true,
            dirPath: '/h/.claude',
            status: 'ok',
            hint: null,
          },
        ],
      },
    }
    // The first answer goes to the sidebar.
    answer('GET /api/agents', listed, listed, { status: 200, body: { agents: [] } })
    answer('DELETE /api/agents/A1', { status: 204 })
    await open('/agents')
    await wrapper.findAll('button').find((b) => b.text() === 'Remove')!.trigger('click')
    await settle()
    await wrapper.find('[data-test=confirm-remove]').trigger('click')
    await settle()
    expect(document.activeElement).toBe(wrapper.find('[data-test=add-agent]').element)
  })
})

describe('layout', () => {
  const agentA1 = {
    id: 'A1',
    name: 'work',
    kind: 'claude',
    kindName: 'Claude Code',
    isDefaultDir: true,
    dirPath: '/h/.claude',
    status: 'ok',
    hint: null,
  }

  /** Signed in, with one agent (or none) and these sessions on the list. */
  function signedInWith(sessions: Session[], agents: unknown[] = [agentA1]) {
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/agents', { status: 200, body: { agents } })
    answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
    for (const s of sessions) answer(`GET /api/sessions/${s.id}/items`, 'pending')
  }

  /** Like reloading the page: the app forgets everything it held. */
  function reload() {
    wrapper.unmount()
    resetSession()
    resetSessions()
  }

  beforeEach(() => {
    localStorage.removeItem('alweice-hub-sidebar')
    localStorage.removeItem('alweice-hub-folders')
    closeDialog()
    setDrawer(false)
  })

  const path = () => router.currentRoute.value.path
  const card = (id: string) => wrapper.get(`[data-test=session][href="/sessions/${id}"]`)
  const shownTitle = () => wrapper.get('[data-test=session-header] h1').text()
  const emptyTitle = () => wrapper.get('[data-test=empty-title]').text()

  it('no tabs; the address picks the conversation', async () => {
    signedInWith([sessionOf('S2'), sessionOf('S1')])
    await open('/')
    expect(wrapper.find('[data-test=tabs]').exists()).toBe(false)
    expect(wrapper.find('[data-test=tab]').exists()).toBe(false)

    await card('S1').trigger('click')
    await settle()
    expect(path()).toBe('/sessions/S1')
    expect(shownTitle()).toBe('Title S1')
    expect(card('S1').attributes('aria-current')).toBe('page')
    await card('S2').trigger('click')
    await settle()
    expect(path()).toBe('/sessions/S2')
    expect(shownTitle()).toBe('Title S2')
    expect(wrapper.find('[data-test=tabs]').exists()).toBe(false)

    router.back()
    await settle()
    expect(path()).toBe('/sessions/S1')
    expect(shownTitle()).toBe('Title S1')
    expect(card('S1').attributes('aria-current')).toBe('page')
    router.forward()
    await settle()
    expect(shownTitle()).toBe('Title S2')
  })

  it('unknown or removed conversations show the empty state', async () => {
    // Until the list is there: Loading…, not the empty state.
    const list = later()
    signedInWith([])
    answer('GET /api/sessions', list.reply)
    await open('/sessions/NOPE')
    expect(wrapper.get('[data-test=content-loading]').text()).toBe('Loading…')
    expect(wrapper.find('[data-test=empty]').exists()).toBe(false)
    answer('GET /api/sessions/S1/items', 'pending')
    list.give({ status: 200, body: { sessions: [sessionOf('S1')], seq: 0, run: 'R' } })
    await settle()
    // Not on the list: the empty state, and the address stays.
    expect(emptyTitle()).toBe('Pick a conversation')
    expect(path()).toBe('/sessions/NOPE')
    expect(wrapper.find('[data-test=session-header]').exists()).toBe(false)

    // Removed while shown (here by another window).
    await router.push('/sessions/S1')
    await settle()
    expect(shownTitle()).toBe('Title S1')
    lastSocket().serverOpen()
    lastSocket().serverSend({ seq: 0, type: 'hello', session: null, data: { run: 'R' } })
    lastSocket().serverSend({ seq: 1, type: 'session.removed', session: 'S1', data: {} })
    await settle()
    expect(wrapper.find('[data-test=session-header]').exists()).toBe(false)
    expect(emptyTitle()).toBe('No conversations yet')
    expect(path()).toBe('/sessions/S1')
  })

  it('three empty states', async () => {
    const hint = () => wrapper.get('[data-test=empty-hint]').text()
    const action = () => wrapper.get('[data-test=empty-action]')

    signedInWith([], [])
    await open('/')
    expect(emptyTitle()).toBe('No agents registered yet')
    expect(hint()).toBe(
      'Add the agents on this machine in Agent settings, then start a conversation.',
    )
    expect(action().text()).toBe('Agent settings')
    expect(wrapper.get('[data-test=sidebar-no-agents]').text()).toBe('No agents registered yet.')
    await action().trigger('click')
    await settle()
    expect(path()).toBe('/agents')
    reload()

    signedInWith([])
    await open('/')
    expect(emptyTitle()).toBe('No conversations yet')
    expect(hint()).toBe(
      'Pick a registered agent and a working folder to start your first conversation.',
    )
    expect(action().text()).toBe('New conversation')
    expect(wrapper.get('[data-test=sidebar-no-sessions]').text()).toBe(
      'No conversations on this machine yet',
    )
    await action().trigger('click')
    await settle()
    expect(wrapper.get('[role=dialog] h2').text()).toBe('New conversation')
    reload()

    signedInWith([sessionOf('S1')])
    await open('/')
    expect(emptyTitle()).toBe('Pick a conversation')
    expect(hint()).toBe('Choose one on the left, or start a new one.')
    expect(action().text()).toBe('New conversation')
  })

  it('signing in lands on the conversations', async () => {
    answer('GET /api/auth/state', state(true, false), state(true, true))
    answer('POST /api/auth/login', { status: 204 })
    await open('/login')
    await signIn('the password')
    expect(path()).toBe('/')
    expect(emptyTitle()).toBe('No agents registered yet')
    reload()

    // Not signed in: every address goes to /login.
    answer('GET /api/auth/state', state(true, false))
    await open('/sessions/x')
    expect(path()).toBe('/login')
    expect(wrapper.find('[data-test=sidebar]').exists()).toBe(false)
    reload()

    // Any other address: /.
    signedInWith([])
    await open('/somewhere/else')
    expect(path()).toBe('/')
  })

  it('sidebar collapses and resizes', async () => {
    signedInWith([sessionOf('S1')])
    await open('/')
    const aside = () => wrapper.get('aside')
    const grid = () => (wrapper.get('[data-test=sidebar]').element.parentElement as HTMLElement)
    const cols = () => grid().style.getPropertyValue('--rail-cols')
    const saved = () => JSON.parse(localStorage.getItem('alweice-hub-sidebar') ?? 'null')
    expect(cols()).toBe('280px minmax(0,1fr)')

    const hide = wrapper.get('[data-test=hide-sidebar]')
    expect(hide.attributes('aria-label')).toBe('Hide sidebar')
    expect(wrapper.find('[data-test=show-sidebar]').exists()).toBe(false)
    await hide.trigger('click')
    expect(aside().classes()).toContain('md:hidden')
    expect(cols()).toBe('minmax(0,1fr)')
    const show = wrapper.get('[data-test=show-sidebar]')
    expect(show.attributes('aria-label')).toBe('Show sidebar')
    expect(show.attributes('data-tip')).toBe('Show sidebar')
    expect(saved()).toEqual({ width: 280, collapsed: true })
    reload()
    signedInWith([sessionOf('S1')])
    await open('/')
    expect(aside().classes()).toContain('md:hidden')
    await wrapper.get('[data-test=show-sidebar]').trigger('click')
    expect(aside().classes()).not.toContain('md:hidden')
    expect(wrapper.find('[data-test=show-sidebar]').exists()).toBe(false)

    const handle = wrapper.get('[role=separator]')
    expect(handle.attributes('aria-label')).toBe('Drag to resize, double-click to reset')
    expect(handle.attributes('aria-valuemin')).toBe('220')
    expect(handle.attributes('aria-valuemax')).toBe('480')
    const now = () => handle.attributes('aria-valuenow')
    const key = (k: string) => handle.trigger('keydown', { key: k })
    expect(now()).toBe('280')
    await key('ArrowRight')
    expect(now()).toBe('296')
    expect(cols()).toBe('296px minmax(0,1fr)')
    await key('ArrowLeft')
    await key('ArrowLeft')
    expect(now()).toBe('264')
    await key('Home')
    expect(now()).toBe('220')
    await key('ArrowLeft')
    expect(now()).toBe('220')
    await key('End')
    expect(now()).toBe('480')
    await key('ArrowRight')
    expect(now()).toBe('480')
    expect(saved()).toEqual({ width: 480, collapsed: false })
    reload()
    signedInWith([sessionOf('S1')])
    await open('/')
    expect(wrapper.get('[role=separator]').attributes('aria-valuenow')).toBe('480')
    await wrapper.get('[role=separator]').trigger('dblclick')
    expect(wrapper.get('[role=separator]').attributes('aria-valuenow')).toBe('280')
    expect(saved()).toEqual({ width: 280, collapsed: false })
  })

  it('connection lost banner', async () => {
    signedInWith([])
    await open('/')
    lastSocket().serverOpen()
    lastSocket().serverSend({ seq: 0, type: 'hello', session: null, data: { run: 'R' } })
    await settle()
    expect(wrapper.find('[data-test=reconnecting]').exists()).toBe(false)
    lastSocket().serverClose(1006)
    await settle()
    const banner = wrapper.get('[data-test=reconnecting]')
    expect(banner.attributes('role')).toBe('status')
    expect(banner.text()).toBe('Lost the connection to Alweice Hub. Reconnecting…')
  })

  it('ui opens the dialogs in the app', async () => {
    signedInWith([sessionOf('S1', { cwd: 'D:\\work\\repo' })])
    answer('GET /api/agents', { status: 200, body: { agents: [agentA1] } })
    await open('/')
    const dialogTitle = () => wrapper.get('[role=dialog] h2').text()

    await wrapper.get('[data-test=new-session]').trigger('click')
    await settle()
    expect(dialogTitle()).toBe('New conversation')
    expect(wrapper.get<HTMLInputElement>('#new-conversation-folder').element.value).toBe('')
    await button('Cancel').trigger('click')
    await settle()
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)

    answer('GET /api/agents/A1/existing-sessions?cwd=D%3A%5Cwork%5Crepo', {
      status: 200,
      body: { sessions: [] },
    })
    await wrapper.get('[data-test=new-in-folder]').trigger('click')
    await settle()
    expect(dialogTitle()).toBe('New conversation')
    const folder = wrapper.get<HTMLInputElement>('#new-conversation-folder')
    expect(folder.element.value).toBe('D:\\work\\repo')
    expect(folder.attributes('readonly')).toBeDefined()
    await button('Cancel').trigger('click')
    await settle()

    await wrapper.get('[data-test=add-existing]').trigger('click')
    await settle()
    expect(dialogTitle()).toBe('Add existing session')
  })

  it('the narrow-screen drawer opens and closes', async () => {
    signedInWith([sessionOf('S2'), sessionOf('S1')])
    await open('/')
    const aside = () => wrapper.get('aside')
    expect(aside().classes()).toContain('max-md:-translate-x-full')
    expect(aside().classes()).toContain('max-md:invisible')
    expect(wrapper.find('[data-test=scrim]').exists()).toBe(false)
    const openList = wrapper.get('[data-test=open-list]')
    expect(openList.attributes('aria-label')).toBe('Open conversation list')

    await openList.trigger('click')
    expect(aside().classes()).not.toContain('max-md:-translate-x-full')
    await wrapper.get('[data-test=scrim]').trigger('click')
    expect(aside().classes()).toContain('max-md:-translate-x-full')

    await openList.trigger('click')
    await card('S1').trigger('click')
    await settle()
    expect(path()).toBe('/sessions/S1')
    expect(aside().classes()).toContain('max-md:-translate-x-full')
    expect(wrapper.find('[data-test=scrim]').exists()).toBe(false)
  })
})
