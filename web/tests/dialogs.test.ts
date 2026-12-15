import { beforeEach, describe, expect, it } from 'vitest'
import type { Session } from '../src/api'
import { resetSession, session } from '../src/session'
import { resetSessions } from '../src/sessions'
import { closeDialog, openAgentSettings, openNewConversation, ui } from '../src/ui'
import {
  answer,
  calls,
  DEVICE,
  error,
  KINDS,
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

beforeEach(() => closeDialog())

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
const agentsReply = (...agents: unknown[]) => ({ status: 200, body: { agents } })

/** Signed in on /, with these sessions on the list. */
async function signedInWith(...sessions: Session[]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  for (const s of sessions) answer(`GET /api/sessions/${s.id}/items`, 'pending')
  await open('/')
}

const dialog = () => wrapper.find('[role=dialog]')
const dialogs = () => wrapper.findAll('[role=dialog]')
const title = () => document.getElementById(dialog().attributes('aria-labelledby')!)?.textContent
const inDialog = (text: string) => {
  const found = dialog()
    .findAll('button')
    .find((b) => b.text() === text)
  if (!found) throw new Error(`no button "${text}" in the dialog`)
  return found
}

describe('Agent settings', () => {
  /** Opens Agent settings from the sidebar's button. */
  async function openSettings(...sessions: Session[]) {
    await signedInWith(...sessions)
    openAgentSettings()
    await settle()
  }

  const rows = () => wrapper.findAll('[data-test=agent]')
  const rowButton = (i: number, text: string) =>
    rows()
      [i]!.findAll('button')
      .find((b) => b.text() === text)!

  it('agent settings opens with every part', async () => {
    await openSettings()
    expect(dialogs()).toHaveLength(1)
    expect(title()).toBe('Agent settings')
    const scan = dialog().find('[data-test=scan]')
    expect(scan.find('h3').text()).toBe('Detected CLIs')
    expect(scan.findAll('button').map((b) => b.text())).toContain('Scan again')
    const form = dialog().find('[data-test=add-form]')
    expect(form.find('h3').text()).toBe('Add an agent')
    expect(dialog().find('[data-test=empty]').text()).toBe(
      'No agents registered on this machine. Add one above to pick it for new conversations.',
    )
    expect(inDialog('Refresh').exists()).toBe(true)

    // Done, Escape and the backdrop each close it.
    await inDialog('Done').trigger('click')
    await settle()
    expect(dialog().exists()).toBe(false)
    expect(ui.dialog).toBe('none')

    openAgentSettings()
    await settle()
    dialog().element.dispatchEvent(new Event('cancel', { cancelable: true }))
    await settle()
    expect(dialog().exists()).toBe(false)

    openAgentSettings()
    await settle()
    await dialog().trigger('click')
    await settle()
    expect(dialog().exists()).toBe(false)
  })

  it('agent settings scans', async () => {
    // Still scanning.
    answer('GET /api/agents', agentsReply(), 'pending')
    answer('GET /api/agents/scan', 'pending')
    await openSettings()
    expect(wrapper.find('[data-test=scan-loading]').text()).toBe('Loading…')
    expect(wrapper.find('[data-test=list-loading]').text()).toBe('Loading…')
    closeDialog()
    await settle()

    // An error from the core.
    answer('GET /api/agents', agentsReply())
    answer('GET /api/agents/scan', error(404, 'NOT_FOUND', 'Not found.'))
    openAgentSettings()
    await settle()
    expect(wrapper.find('[data-test=scan-failed]').text()).toBe(
      "Can't reach Alweice Hub. Is it running? Start it with alweice-hub start.",
    )
    closeDialog()
    await settle()

    // Nothing found.
    answer('GET /api/agents/scan', { status: 200, body: { clis: [], candidates: [] } })
    openAgentSettings()
    await settle()
    expect(wrapper.find('[data-test=no-cli]').text()).toBe(
      'No supported agent was found on this machine (Claude Code, Antigravity CLI, Codex). Install one, then scan again.',
    )

    // Found, and Scan again asks again.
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
    const before = calls.filter((c) => c.path === '/api/agents/scan').length
    await inDialog('Scan again').trigger('click')
    await settle()
    expect(calls.filter((c) => c.path === '/api/agents/scan')).toHaveLength(before + 1)
    const clis = wrapper.findAll('[data-test=cli]').map((c) => c.text())
    expect(clis).toHaveLength(2)
    expect(clis[0]).toContain('Claude Code')
    expect(clis[0]).toContain('/bin/claude')
    expect(clis[0]).toContain('2.1.337')
    expect(clis[1]).toContain('Antigravity CLI')
    expect(clis[1]).toContain('Unknown version')
  })

  it('agent settings adds', async () => {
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
    await openSettings()
    const form = () => wrapper.find('[data-test=add-form]')

    // The types come from the core; a type with its own folders has the folder field.
    expect(form().find('#add-type-label').text()).toBe('Type')
    expect(form().find('#add-type').text()).toContain('Claude Code')
    expect(form().find('label[for=add-folder]').text()).toBe('Config folder')
    expect(form().find('#add-folder').attributes('placeholder')).toBe(
      'Leave empty for the default folder',
    )
    expect(form().find('label[for=add-name]').text()).toBe('Name')
    expect(form().find('#add-name').attributes('placeholder')).toBe('e.g. claude work')
    expect(form().find('[data-test=add-agent]').text()).toBe('Add')
    const labels = form()
      .findAll('[data-test=suggestion]')
      .map((s) => s.text())
    expect(labels).toEqual(['~/.claude (default)', '~/.claude-person'])

    // Errors go next to the field they are about.
    answer(
      'POST /api/agents',
      error(409, 'DUPLICATE_NAME', 'An agent named "work" already exists.'),
      error(400, 'DIR_NOT_FOUND', 'Folder not found: /nope'),
      error(409, 'DUPLICATE_DIR', '~/.claude is already registered as "work".'),
      error(400, 'UNKNOWN_KIND', 'Unknown kind.'),
      { status: 201, body: agentOf('A9', { name: 'p', dirPath: '/h/.claude-person' }) },
    )
    await form().find('#add-folder').setValue('/nope')
    await form().find('#add-name').setValue('work')
    await form().trigger('submit')
    await settle()
    expect(form().find('[data-test=name-error]').text()).toBe(
      'An agent named "work" already exists.',
    )
    expect(form().find('[data-test=name-error]').attributes('role')).toBe('alert')
    await form().trigger('submit')
    await settle()
    expect(form().find('[data-test=name-error]').exists()).toBe(false)
    expect(form().find('[data-test=folder-error]').text()).toBe('Folder not found: /nope')
    await form().trigger('submit')
    await settle()
    expect(form().find('[data-test=folder-error]').text()).toBe(
      '~/.claude is already registered as "work".',
    )
    await form().trigger('submit')
    await settle()
    expect(form().find('[data-test=folder-error]').exists()).toBe(false)
    expect(form().find('[data-test=kind-error]').text()).toBe('Unknown kind.')

    // Added: on the list, the sidebar asked again, the form emptied.
    await form().findAll('[data-test=suggestion]')[1]!.trigger('click')
    expect(form().find<HTMLInputElement>('#add-folder').element.value).toBe('/h/.claude-person')
    await form().find('#add-name').setValue('p')
    answer('GET /api/agents', agentsReply(agentOf('A9', { name: 'p', dirPath: '/h/.claude-person' })))
    const sessionsBefore = calls.filter((c) => c.path === '/api/sessions').length
    await form().trigger('submit')
    await settle()
    const posts = calls.filter((c) => c.method === 'POST' && c.path === '/api/agents')
    expect(posts).toHaveLength(5)
    expect(JSON.parse(posts[4]!.body!)).toEqual({
      kind: 'claude',
      dir: '/h/.claude-person',
      name: 'p',
    })
    expect(rows()).toHaveLength(1)
    expect(rows()[0]!.find('[data-test=name]').text()).toBe('p')
    expect(calls.filter((c) => c.path === '/api/sessions').length).toBeGreaterThan(sessionsBefore)
    expect(form().find<HTMLInputElement>('#add-folder').element.value).toBe('')
    expect(form().find<HTMLInputElement>('#add-name').element.value).toBe('')
    expect(form().find('[role=alert]').exists()).toBe(false)
    expect(wrapper.find('aside').text()).not.toContain('No agents registered yet.')

    // An empty folder is the default one.
    answer('POST /api/agents', { status: 201, body: agentOf() })
    await form().find('#add-name').setValue('work')
    await form().trigger('submit')
    await settle()
    expect(JSON.parse(calls.filter((c) => c.method === 'POST').at(-1)!.body!)).toEqual({
      kind: 'claude',
      dir: null,
      name: 'work',
    })

    // A type without its own folders has no folder field, and sends none.
    await form().find('#add-type').trigger('keydown', { key: 'ArrowDown' })
    await settle()
    const list = wrapper.find('[role=listbox]')
    expect(list.findAll('[role=option]').map((o) => o.text())).toEqual([
      'Claude Code',
      'Antigravity CLI',
    ])
    await list.trigger('keydown', { key: 'ArrowDown' })
    await list.trigger('keydown', { key: 'Enter' })
    await settle()
    expect(dialogs()).toHaveLength(1)
    expect(form().find('#add-type').text()).toContain('Antigravity CLI')
    expect(form().find('#add-folder').exists()).toBe(false)
    expect(form().find('[data-test=suggestion]').exists()).toBe(false)
    await form().find('#add-name').setValue('g')
    await form().trigger('submit')
    await settle()
    expect(JSON.parse(calls.filter((c) => c.method === 'POST').at(-1)!.body!)).toEqual({
      kind: 'agy',
      dir: null,
      name: 'g',
    })
  })

  it('agent settings lists and renames', async () => {
    // The sidebar's list comes first, then the dialog's.
    answer(
      'GET /api/agents',
      agentsReply(),
      agentsReply(
        agentOf(),
        agentOf('A2', {
          name: 'person',
          isDefaultDir: false,
          dirPath: '/h/.claude-person',
          status: 'not_signed_in',
          hint: 'Run claude with CLAUDE_CONFIG_DIR=/h/.claude-person to sign in',
        }),
        agentOf('A3', {
          name: 'gone cli',
          status: 'cli_not_found',
          hint: 'claude not found on PATH. Install it, then refresh.',
        }),
        agentOf('A4', {
          name: 'gone dir',
          isDefaultDir: false,
          dirPath: '/x',
          status: 'dir_missing',
          hint: '/x no longer exists. Restore it, or remove this agent.',
        }),
      ),
    )
    await openSettings()
    expect(rows().map((r) => r.find('[data-test=name]').text())).toEqual([
      'work',
      'person',
      'gone cli',
      'gone dir',
    ])
    expect(rows().map((r) => r.find('[data-test=status]').text())).toEqual([
      'Ready',
      'Not signed in',
      'CLI not found',
      'Folder missing',
    ])
    const hints = rows().map((r) => r.find('[data-test=hint]'))
    expect(hints[0]!.exists()).toBe(false)
    expect(hints[1]!.text()).toBe('Run claude with CLAUDE_CONFIG_DIR=/h/.claude-person to sign in')
    expect(hints[2]!.text()).toBe('claude not found on PATH. Install it, then refresh.')
    expect(hints[3]!.text()).toBe('/x no longer exists. Restore it, or remove this agent.')
    expect(rows()[0]!.find('[data-test=folder]').text()).toBe('/h/.claude (default)')
    expect(rows()[1]!.find('[data-test=folder]').text()).toBe('/h/.claude-person')
    expect(rows()[0]!.text()).toContain('Claude Code')

    // Rename in the row; the core's message stays in the row.
    answer(
      'PATCH /api/agents/A1',
      error(409, 'DUPLICATE_NAME', 'An agent named "person" already exists.'),
      { status: 200, body: agentOf('A1', { name: 'job' }) },
    )
    await rowButton(0, 'Rename').trigger('click')
    await settle()
    const input = () => rows()[0]!.find('[data-test=rename-input]')
    expect(input().attributes('aria-label')).toBe('Name')
    expect(document.activeElement).toBe(input().element)
    expect((input().element as HTMLInputElement).value).toBe('work')
    await input().setValue('person')
    await input().trigger('submit')
    await settle()
    expect(rows()[0]!.find('[data-test=rename-error]').text()).toBe(
      'An agent named "person" already exists.',
    )
    answer('GET /api/agents', agentsReply(agentOf('A1', { name: 'job' })))
    await input().setValue('job')
    await rows()[0]!.find('form').trigger('submit')
    await settle()
    const patches = calls.filter((c) => c.method === 'PATCH')
    expect(JSON.parse(patches[1]!.body!)).toEqual({ name: 'job' })
    expect(rows()[0]!.find('[data-test=rename-input]').exists()).toBe(false)
    expect(rows()[0]!.find('[data-test=name]').text()).toBe('job')

    // Escape leaves renaming, not the dialog; Cancel too.
    await rowButton(0, 'Rename').trigger('click')
    await settle()
    const esc = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })
    input().element.dispatchEvent(esc)
    await settle()
    expect(esc.defaultPrevented).toBe(true)
    expect(input().exists()).toBe(false)
    expect(dialog().exists()).toBe(true)
    await rowButton(0, 'Rename').trigger('click')
    await settle()
    await rowButton(0, 'Cancel').trigger('click')
    await settle()
    expect(input().exists()).toBe(false)

    // Renaming an agent removed elsewhere lists again.
    answer('PATCH /api/agents/A1', error(404, 'NOT_FOUND', 'Agent not found.'))
    answer('GET /api/agents', agentsReply())
    await rowButton(0, 'Rename').trigger('click')
    await settle()
    await rows()[0]!.find('form').trigger('submit')
    await settle()
    expect(rows()).toHaveLength(0)
    expect(wrapper.find('[data-test=empty]').exists()).toBe(true)

    // Refresh lists again.
    answer('GET /api/agents', agentsReply(agentOf()))
    await inDialog('Refresh').trigger('click')
    await settle()
    expect(rows()).toHaveLength(1)

    // A failed list says so, with Retry.
    answer('GET /api/agents', error(404, 'NOT_FOUND', 'Not found.'), agentsReply(agentOf()))
    await inDialog('Refresh').trigger('click')
    await settle()
    const failed = wrapper.find('[data-test=list-failed]')
    expect(failed.text()).toContain(
      "Can't reach Alweice Hub. Is it running? Start it with alweice-hub start.",
    )
    await inDialog('Retry').trigger('click')
    await settle()
    expect(rows()).toHaveLength(1)
  })

  it('agent settings: a suggestion or the folder picker fills the folder', async () => {
    answer('GET /api/agents/scan', {
      status: 200,
      body: {
        clis: [],
        candidates: [
          { kind: 'claude', dir: null, label: '~/.claude (default)' },
          { kind: 'claude', dir: '/h/.claude-person', label: '~/.claude-person' },
        ],
      },
    })
    await openSettings()
    const form = () => wrapper.find('[data-test=add-form]')
    const addFolder = () => form().find<HTMLInputElement>('#add-folder')
    const suggestion = (i: number) => form().findAll('[data-test=suggestion]')[i]!

    // The default folder has no dir: its label without " (default)" goes in.
    await suggestion(1).trigger('click')
    expect(addFolder().element.value).toBe('/h/.claude-person')
    await suggestion(0).trigger('click')
    expect(addFolder().element.value).toBe('~/.claude')

    // The folder button opens the picker at what is in the field; picking fills it in.
    answer('GET /api/dirs?path=~%2F.claude', {
      status: 200,
      body: { path: '/h/.claude', parent: '/h', dirs: ['projects'], roots: ['/'] },
    })
    const browse = form().find('[data-test=browse-config-folder]')
    expect(browse.attributes('aria-label')).toBe('Browse folders')
    await browse.trigger('click')
    await settle()
    expect(dialogs()).toHaveLength(2)
    expect(calls.filter((c) => c.path.startsWith('/api/dirs')).map((c) => c.path)).toEqual([
      '/api/dirs?path=~%2F.claude',
    ])
    await wrapper.find('[data-test=folder-pick]').trigger('click')
    await settle()
    expect(dialogs()).toHaveLength(1)
    expect(addFolder().element.value).toBe('/h/.claude')
    expect(title()).toBe('Agent settings')

    // Cancel in the picker leaves the field as it was.
    answer('GET /api/dirs?path=%2Fh%2F.claude', {
      status: 200,
      body: { path: '/h/.claude', parent: '/h', dirs: ['projects'], roots: ['/'] },
    })
    await form().find('[data-test=browse-config-folder]').trigger('click')
    await settle()
    const picker = wrapper.findAll('[role=dialog]')[1]!
    await picker
      .findAll('button')
      .find((b) => b.text() === 'Cancel')!
      .trigger('click')
    await settle()
    expect(dialogs()).toHaveLength(1)
    expect(addFolder().element.value).toBe('/h/.claude')
  })

  it('agent settings sets and clears the default agent', async () => {
    answer('GET /api/agents', {
      status: 200,
      body: { agents: [agentOf('A1'), agentOf('A5', { name: 'job' })], defaultAgentId: 'A1' },
    })
    answer('PUT /api/agents/default', { status: 204 })
    await openSettings()
    const badges = () => rows().map((r) => r.find('[data-test=default-badge]').exists())
    const toggles = () => rows().map((r) => r.find('[data-test=toggle-default]').text())
    const puts = () => calls.filter((c) => c.method === 'PUT' && c.path === '/api/agents/default')

    expect(rows()[0]!.find('[data-test=default-badge]').text()).toBe('Default')
    expect(badges()).toEqual([true, false])
    expect(toggles()).toEqual(['Clear default', 'Set as default'])

    // Another agent becomes the default.
    await rows()[1]!.find('[data-test=toggle-default]').trigger('click')
    await settle()
    expect(JSON.parse(puts()[0]!.body!)).toEqual({ id: 'A5' })
    expect(badges()).toEqual([false, true])
    expect(toggles()).toEqual(['Set as default', 'Clear default'])

    // Clearing it leaves none.
    await rows()[1]!.find('[data-test=toggle-default]').trigger('click')
    await settle()
    expect(JSON.parse(puts()[1]!.body!)).toEqual({ id: null })
    expect(badges()).toEqual([false, false])
    expect(toggles()).toEqual(['Set as default', 'Set as default'])

    // Refused (the agent was removed meanwhile): the list is read again.
    answer('PUT /api/agents/default', error(404, 'AGENT_NOT_FOUND', 'Agent not found.'))
    answer('GET /api/agents', {
      status: 200,
      body: { agents: [agentOf('A1')], defaultAgentId: null },
    })
    await rows()[1]!.find('[data-test=toggle-default]').trigger('click')
    await settle()
    expect(rows()).toHaveLength(1)
    expect(badges()).toEqual([false])
  })

  it('agent settings: a stopped core shows the message with Retry', async () => {
    answer('GET /api/agents', agentsReply(), 'network-error')
    await openSettings()
    expect(wrapper.find('[data-test=unreachable]').text()).toContain(
      "Can't reach Alweice Hub. Is it running? Start it with alweice-hub start.",
    )
    expect(wrapper.find('[data-test=unreachable] button').text()).toBe('Retry')
  })

  it('agent settings: clicking the Type button again closes its list', async () => {
    await openSettings()
    const type = wrapper.find('#add-type')
    await type.trigger('mousedown')
    await type.trigger('click')
    await settle()
    expect(type.attributes('aria-expanded')).toBe('true')
    // A browser would move focus off the list on this mousedown (closing it before the click)
    // unless the mousedown is cancelled.
    const press = new MouseEvent('mousedown', { bubbles: true, cancelable: true })
    type.element.dispatchEvent(press)
    expect(press.defaultPrevented).toBe(true)
    await type.trigger('click')
    await settle()
    expect(type.attributes('aria-expanded')).toBe('false')
    expect(dialogs()).toHaveLength(1)
  })

  it('agent settings removes after asking', async () => {
    const sessions = [
      sessionOf('S1', { agentId: 'A1', state: 'running' }),
      sessionOf('S2', { agentId: 'A1', state: 'waiting' }),
      sessionOf('S3', { agentId: 'A1' }),
      sessionOf('S4', { agentId: 'A2', agentName: 'job' }),
    ]
    const both = agentsReply(agentOf(), agentOf('A2', { name: 'job', dirPath: '/h/.job' }))
    answer('GET /api/agents', both)
    await openSettings(...sessions)

    // Each agent counts only its own conversations, and only says what applies.
    await rowButton(1, 'Remove').trigger('click')
    await settle()
    expect(rows()[1]!.find('[data-test=remove-text]').text()).toBe(
      'Remove "job"? Removes only this entry from the Hub; the folder /h/.job is left alone. Its 1 conversation(s) will also be removed from the list.',
    )
    await rowButton(1, 'Cancel').trigger('click')
    await settle()
    expect(rows()[1]!.find('[data-test=remove-text]').exists()).toBe(false)
    expect(rows()[1]!.find('[data-test=name]').text()).toBe('job')

    await rowButton(0, 'Remove').trigger('click')
    await settle()
    expect(rows()[0]!.find('[data-test=remove-text]').text()).toBe(
      'Remove "work"? Removes only this entry from the Hub; the folder /h/.claude is left alone. Its 3 conversation(s) will also be removed from the list. 2 of them are running and will be ended.',
    )
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false)

    // Another error stays in the row.
    answer('DELETE /api/agents/A1', error(409, 'BUSY', 'Try again.'))
    await rows()[0]!.find('[data-test=confirm-remove]').trigger('click')
    await settle()
    expect(rows()[0]!.find('[data-test=remove-error]').text()).toBe('Try again.')

    // Removed: its conversations leave the sidebar, the list is read again, focus goes to Add.
    const del = later()
    answer('DELETE /api/agents/A1', del.reply)
    answer('GET /api/agents', agentsReply(agentOf('A2', { name: 'job', dirPath: '/h/.job' })))
    answer('GET /api/sessions', { status: 200, body: { sessions: [sessions[3]], seq: 0, run: 'R' } })
    await rows()[0]!.find('[data-test=confirm-remove]').trigger('click')
    await settle()
    // Waiting for the core: not sent twice.
    expect(rows()[0]!.find('[data-test=confirm-remove]').attributes('disabled')).toBeDefined()
    del.give({ status: 204 })
    await settle()
    const deletes = calls.filter((c) => c.method === 'DELETE' && c.path === '/api/agents/A1')
    expect(deletes).toHaveLength(2)
    expect(deletes[1]!.headers['Content-Type']).toBe('application/json')
    expect(rows().map((r) => r.find('[data-test=name]').text())).toEqual(['job'])
    expect(
      wrapper
        .find('aside')
        .findAll('[data-test=session-title]')
        .map((t) => t.text()),
    ).toEqual(['Title S4'])
    expect(document.activeElement).toBe(wrapper.find('[data-test=add-agent]').element)

    // Already gone counts as removed.
    answer('DELETE /api/agents/A2', error(404, 'NOT_FOUND', 'Agent not found.'))
    answer('GET /api/agents', agentsReply())
    answer('GET /api/sessions', { status: 200, body: { sessions: [], seq: 0, run: 'R' } })
    await rowButton(0, 'Remove').trigger('click')
    await settle()
    expect(rows()[0]!.find('[data-test=remove-text]').text()).toBe(
      'Remove "job"? Removes only this entry from the Hub; the folder /h/.job is left alone. Its 1 conversation(s) will also be removed from the list.',
    )
    await rows()[0]!.find('[data-test=confirm-remove]').trigger('click')
    await settle()
    expect(rows()).toHaveLength(0)
    expect(wrapper.find('aside').find('[data-test=session]').exists()).toBe(false)
    expect(dialog().exists()).toBe(true)
  })
})

describe('New conversation', () => {
  const AGENTS = agentsReply(
    agentOf('A1'),
    agentOf('A2', { name: 'off', status: 'not_signed_in' }),
    agentOf('A3', { name: 'gone', status: 'cli_not_found' }),
    agentOf('A4', { name: 'moved', status: 'dir_missing' }),
    agentOf('A5', { name: 'job' }),
  )
  const LIST = 'GET /api/agents/A1/existing-sessions?cwd=%2Fw'
  const found = (agentSessionId: string, title: string, updatedAt: number | null, added = false) => ({
    agentSessionId,
    title,
    updatedAt,
    added,
  })

  /** Opens New conversation from the sidebar's + (or a folder's, with `preset`). */
  async function openNew(preset?: { cwd: string }, ...sessions: Session[]) {
    answer('GET /api/agents', AGENTS)
    await signedInWith(...sessions)
    openNewConversation(preset)
    await settle()
  }

  const folder = () => wrapper.find<HTMLInputElement>('#new-conversation-folder')
  const status = () => wrapper.find('[data-test=existing-status]')
  const listCalls = () => calls.filter((c) => c.path.includes('/existing-sessions'))

  /** Types in the folder field without leaving it. */
  async function typeFolder(path: string) {
    folder().element.value = path
    await folder().trigger('input')
  }

  /** Fills in the folder and leaves the field, which lists. */
  async function folderIs(path: string) {
    await folder().setValue(path)
    await folder().trigger('change')
    await settle()
  }

  /** The options of a menu, opened with the keyboard and closed again. */
  async function optionsOf(id: string) {
    await wrapper.find(`#${id}`).trigger('keydown', { key: 'ArrowDown' })
    await settle()
    const options = wrapper.findAll(`#${id}-list [role=option]`).map((o) => ({
      text: o.text(),
      disabled: o.attributes('aria-disabled') === 'true',
    }))
    await wrapper.find(`#${id}-list`).trigger('keydown', { key: 'Escape' })
    await settle()
    return options
  }

  /** Picks option `i` of the Conversation menu. */
  async function pick(i: number) {
    await wrapper.find('#new-conversation-pick').trigger('keydown', { key: 'ArrowDown' })
    await settle()
    await wrapper.findAll('#new-conversation-pick-list [role=option]')[i]!.trigger('mousedown')
    await settle()
  }

  it('new conversation fields', async () => {
    await openNew()
    expect(dialogs()).toHaveLength(1)
    expect(title()).toBe('New conversation')
    expect(wrapper.find('#new-conversation-agent-label').text()).toBe('Agent')
    expect(wrapper.find('label[for=new-conversation-folder]').text()).toBe('Working folder')
    expect(folder().attributes('placeholder')).toBe('Absolute path')
    expect(folder().attributes('readonly')).toBeUndefined()
    expect(wrapper.find('#new-conversation-pick-label').text()).toBe('Conversation')
    expect(wrapper.find('#new-conversation-pick').text()).toBe('New conversation')
    expect(wrapper.find('[data-test=browse-working-folder]').attributes('aria-label')).toBe(
      'Browse folders',
    )

    // Only ready agents can be picked; the first of them is.
    expect(wrapper.find('#new-conversation-agent').text()).toBe('work')
    expect(await optionsOf('new-conversation-agent')).toEqual([
      { text: 'work', disabled: false },
      { text: 'off (Not signed in)', disabled: true },
      { text: 'gone (CLI not found)', disabled: true },
      { text: 'moved (Folder missing)', disabled: true },
      { text: 'job', disabled: false },
    ])
    await wrapper.find('#new-conversation-agent').trigger('keydown', { key: 'ArrowDown' })
    await settle()
    await wrapper.findAll('#new-conversation-agent-list [role=option]')[1]!.trigger('mousedown')
    await settle()
    expect(wrapper.find('#new-conversation-agent').text()).toBe('work')
    await wrapper.find('#new-conversation-agent-list').trigger('keydown', { key: 'Escape' })
    await settle()

    // Cancel closes it.
    await inDialog('Cancel').trigger('click')
    await settle()
    expect(dialog().exists()).toBe(false)
    expect(ui.dialog).toBe('none')

    // No agent can be used: say so, with the way to Agent settings.
    answer('GET /api/agents', agentsReply(agentOf('A2', { name: 'off', status: 'not_signed_in' })))
    openNewConversation()
    await settle()
    const none = wrapper.find('[data-test=no-available-agents]')
    expect(none.text()).toContain('No available agents.')
    expect(wrapper.find('[data-test=start-conversation]').exists()).toBe(false)
    expect(wrapper.find('#new-conversation-folder').exists()).toBe(false)
    await inDialog('Agent settings').trigger('click')
    await settle()
    expect(dialogs()).toHaveLength(1)
    expect(title()).toBe('Agent settings')
    expect(router.currentRoute.value.path).toBe('/')
  })

  it('new conversation lists earlier ones', async () => {
    const answerList = later()
    answer(LIST, answerList.reply)
    await openNew()

    // Nothing is listed without a folder; typing alone does not list.
    expect(listCalls()).toHaveLength(0)
    await typeFolder('/w')
    await settle()
    expect(listCalls()).toHaveLength(0)

    // Leaving the field lists, saying so meanwhile.
    await folder().trigger('change')
    await settle()
    expect(listCalls().map((c) => c.path)).toEqual([LIST.slice(4)])
    expect(status().text()).toBe('Looking for earlier conversations…')
    answerList.give({
      status: 200,
      body: {
        sessions: [
          found('X1', 'First', 1765000000),
          found('X2', '', null),
          found('X3', 'Third', 1764000000, true),
        ],
      },
    })
    await settle()
    expect(status().exists()).toBe(false)
    expect(await optionsOf('new-conversation-pick')).toEqual([
      { text: 'New conversation', disabled: false },
      { text: `First${new Date(1765000000 * 1000).toLocaleString()}`, disabled: false },
      { text: 'New conversation', disabled: false },
      { text: `Third${new Date(1764000000 * 1000).toLocaleString()} · Added`, disabled: true },
    ])
    // Neither the keys nor the mouse pick one already added.
    await pick(3)
    expect(wrapper.find('#new-conversation-pick').text()).toBe('New conversation')
    await wrapper.find('#new-conversation-pick-list').trigger('keydown', { key: 'Escape' })
    await settle()

    // Leaving the field again without a change does not list again; Enter does.
    await pick(1)
    expect(wrapper.find('#new-conversation-pick').text()).toBe('First')
    await folder().trigger('change')
    await settle()
    expect(listCalls()).toHaveLength(1)
    await folder().trigger('keydown', { key: 'Enter' })
    await settle()
    expect(listCalls()).toHaveLength(2)
    expect(wrapper.find('#new-conversation-pick').text()).toBe('New conversation')
    expect(calls.some((c) => c.method === 'POST')).toBe(false)

    // Another agent lists again, from New conversation.
    await pick(1)
    answer('GET /api/agents/A5/existing-sessions?cwd=%2Fw', { status: 200, body: { sessions: [] } })
    await wrapper.find('#new-conversation-agent').trigger('keydown', { key: 'ArrowDown' })
    await settle()
    await wrapper.findAll('#new-conversation-agent-list [role=option]')[4]!.trigger('mousedown')
    await settle()
    expect(listCalls().at(-1)!.path).toBe('/api/agents/A5/existing-sessions?cwd=%2Fw')
    expect(wrapper.find('#new-conversation-pick').text()).toBe('New conversation')
    expect(status().text()).toBe('No earlier conversations for job in /w.')
  })

  it('new conversation says why it could not list', async () => {
    answer('GET /api/agents/A1/existing-sessions?cwd=D%3A%5Cw%20x', {
      status: 200,
      body: { sessions: [] },
    })
    answer(
      'GET /api/agents/A1/existing-sessions?cwd=relative',
      error(400, 'CWD_NOT_ABSOLUTE', "relative isn't an absolute path."),
    )
    answer(
      'GET /api/agents/A1/existing-sessions?cwd=%2Fnope',
      error(400, 'CWD_NOT_FOUND', "/nope doesn't exist or isn't a folder."),
    )
    answer(
      'GET /api/agents/A1/existing-sessions?cwd=%2Foff',
      error(409, 'AGENT_UNAVAILABLE', 'Run claude in a terminal to sign in'),
    )
    answer(
      'GET /api/agents/A1/existing-sessions?cwd=%2Fgone',
      error(404, 'AGENT_NOT_FOUND', 'Agent not found.'),
    )
    answer(LIST, error(502, 'LIST_FAILED', 'No reply within 30 seconds.'))
    await openNew()

    await folderIs('D:\\w x')
    expect(status().text()).toBe('No earlier conversations for work in D:\\w x.')
    await folderIs('relative')
    expect(status().text()).toBe("relative isn't an absolute path.")
    expect(status().attributes('role')).toBe('alert')
    await folderIs('/nope')
    expect(status().text()).toBe("/nope doesn't exist or isn't a folder.")
    await folderIs('/off')
    expect(status().text()).toBe('Run claude in a terminal to sign in')
    await folderIs('/gone')
    expect(status().text()).toBe('Agent not found.')
    await folderIs('/w')
    expect(status().text()).toBe("Couldn't list work's conversations: No reply within 30 seconds.")
    expect(wrapper.find('#new-conversation-pick').text()).toBe('New conversation')
    // The core is up: only the dialog says what went wrong.
    expect(session.phase).toBe('ready')

    // An answer for a folder no longer filled in is dropped.
    const slow = later()
    answer(LIST, slow.reply)
    await folder().trigger('keydown', { key: 'Enter' })
    await settle()
    await typeFolder('/w2')
    await settle()
    slow.give({ status: 200, body: { sessions: [found('X1', 'First', 1)] } })
    await settle()
    expect(status().exists()).toBe(false)
    expect(await optionsOf('new-conversation-pick')).toEqual([
      { text: 'New conversation', disabled: false },
    ])
  })

  it('new conversation starts', async () => {
    answer(LIST, { status: 200, body: { sessions: [] } })
    answer(
      'POST /api/sessions',
      error(400, 'CWD_NOT_FOUND', "D:\\nope doesn't exist or isn't a folder."),
      error(502, 'AGENT_START_FAILED', 'claude exited: boom'),
      'pending',
    )
    await openNew(undefined, sessionOf('S1'))
    const start = () => wrapper.find('[data-test=start-conversation]')
    const failed = () => wrapper.find('[data-test=start-error]')

    // Only with a working folder that is more than white space; no first message is asked for.
    expect(start().text()).toBe('Start conversation')
    expect(start().attributes('disabled')).toBeDefined()
    await typeFolder('   ')
    expect(start().attributes('disabled')).toBeDefined()
    await typeFolder('D:\\nope')
    expect(start().attributes('disabled')).toBeUndefined()

    await wrapper.find('form').trigger('submit')
    await settle()
    expect(failed().text()).toBe(
      "Couldn't start the conversation: D:\\nope doesn't exist or isn't a folder.",
    )
    expect(failed().attributes('role')).toBe('alert')
    const posts = () => calls.filter((c) => c.method === 'POST' && c.path === '/api/sessions')
    expect(JSON.parse(posts()[0]!.body!)).toEqual({
      agentId: 'A1',
      cwd: 'D:\\nope',
      text: '',
    })
    // What was typed stays.
    expect(wrapper.find('#new-conversation-agent').text()).toBe('work')
    expect(folder().element.value).toBe('D:\\nope')

    await wrapper.find('form').trigger('submit')
    await settle()
    expect(failed().text()).toBe("Couldn't start the conversation: claude exited: boom")

    // Waiting for the core: disabled, so it is not sent twice.
    await wrapper.find('form').trigger('submit')
    await settle()
    expect(start().text()).toBe('Starting…')
    expect(start().attributes('disabled')).toBeDefined()
    await wrapper.find('form').trigger('submit')
    await settle()
    expect(posts()).toHaveLength(3)
    closeDialog()
    await settle()

    // Started: on the list, and shown.
    answer('POST /api/sessions', {
      status: 201,
      body: sessionOf('S9', { title: 'hello', state: 'running', updatedAt: 1 }),
    })
    answer('GET /api/sessions/S9/items', 'pending')
    openNewConversation()
    await settle()
    await folderIs('/w')
    await wrapper.find('form').trigger('submit')
    await settle()
    expect(dialog().exists()).toBe(false)
    expect(
      wrapper
        .find('aside')
        .findAll('[data-test=session-title]')
        .map((t) => t.text()),
    ).toEqual(['hello', 'Title S1'])
    expect(router.currentRoute.value.path).toBe('/sessions/S9')
  })

  it('new conversation adds an earlier one', async () => {
    answer(LIST, {
      status: 200,
      body: { sessions: [found('X1', 'First', 1765000000), found('X2', 'Second', 1764000000)] },
    })
    const refused = later()
    answer(
      'POST /api/sessions/import',
      refused.reply,
      error(502, 'LIST_FAILED', 'No reply within 30 seconds.'),
      {
        status: 201,
        body: sessionOf('S9', { agentSessionId: 'X2', title: 'Second', updatedAt: 1766000000 }),
      },
    )
    answer('GET /api/sessions/S9/items', 'pending')
    await openNew(undefined, sessionOf('S1'))
    await folderIs('/w')

    // An earlier one: Add conversation instead of Start conversation.
    await pick(1)
    expect(wrapper.find('[data-test=start-conversation]').exists()).toBe(false)
    const add = () => wrapper.find('[data-test=add-conversation]')
    expect(add().text()).toBe('Add conversation')
    expect(add().attributes('disabled')).toBeUndefined()

    // Refused: the core's message, and the dialog stays; not sent twice meanwhile.
    await wrapper.find('form').trigger('submit')
    await settle()
    expect(add().attributes('disabled')).toBeDefined()
    await wrapper.find('form').trigger('submit')
    await settle()
    refused.give(error(409, 'ALREADY_ADDED', 'This session is already on the list.'))
    await settle()
    const imports = () => calls.filter((c) => c.path === '/api/sessions/import')
    expect(imports()).toHaveLength(1)
    expect(wrapper.find('[data-test=start-error]').text()).toBe(
      'This session is already on the list.',
    )
    expect(dialog().exists()).toBe(true)
    await wrapper.find('form').trigger('submit')
    await settle()
    expect(wrapper.find('[data-test=start-error]').text()).toBe(
      "Couldn't list work's conversations: No reply within 30 seconds.",
    )

    await pick(2)
    await wrapper.find('form').trigger('submit')
    await settle()
    const post = imports().at(-1)!
    expect(post.method).toBe('POST')
    expect(JSON.parse(post.body!)).toEqual({ agentId: 'A1', agentSessionId: 'X2', cwd: '/w' })
    expect(dialog().exists()).toBe(false)
    expect(
      wrapper
        .find('aside')
        .findAll('[data-test=session-title]')
        .map((t) => t.text()),
    ).toEqual(['Second', 'Title S1'])
    expect(router.currentRoute.value.path).toBe('/sessions/S9')
    expect(calls.some((c) => c.path === '/api/sessions' && c.method === 'POST')).toBe(false)
  })

  it("a folder's + brings its folder", async () => {
    answer('GET /api/agents/A1/existing-sessions?cwd=D%3A%5Cwork%5Crepo', {
      status: 200,
      body: { sessions: [found('X1', 'First', 1765000000)] },
    })
    answer('GET /api/agents/A5/existing-sessions?cwd=D%3A%5Cwork%5Crepo', {
      status: 200,
      body: { sessions: [] },
    })
    answer('POST /api/sessions', 'pending')
    await openNew({ cwd: 'D:\\work\\repo' })
    expect(folder().element.value).toBe('D:\\work\\repo')
    expect(folder().attributes('readonly')).toBeDefined()
    // Listed as soon as it opens.
    expect(listCalls().map((c) => c.path)).toEqual([
      '/api/agents/A1/existing-sessions?cwd=D%3A%5Cwork%5Crepo',
    ])
    expect((await optionsOf('new-conversation-pick')).map((o) => o.text)).toHaveLength(2)
    // No folder button: the folder is the one given.
    expect(wrapper.find('[data-test=browse-working-folder]').exists()).toBe(false)
    // Nor recent folders (PRD-36), also for another agent.
    expect(calls.filter((c) => c.path.includes('/recent-folders'))).toEqual([])
    await folder().trigger('focus')
    await folder().trigger('click')
    expect(folder().attributes('aria-expanded')).toBe('false')
    await folder().trigger('blur')
    await wrapper.find('#new-conversation-agent').trigger('keydown', { key: 'ArrowDown' })
    await settle()
    await wrapper.findAll('#new-conversation-agent-list [role=option]')[4]!.trigger('mousedown')
    await settle()
    expect(wrapper.find('#new-conversation-agent').text()).toBe('job')
    expect(folder().element.value).toBe('D:\\work\\repo')
    expect(calls.filter((c) => c.path.includes('/recent-folders'))).toEqual([])
    expect(folder().attributes('aria-expanded')).toBe('false')
    await wrapper.find('#new-conversation-agent').trigger('keydown', { key: 'ArrowDown' })
    await settle()
    await wrapper.findAll('#new-conversation-agent-list [role=option]')[0]!.trigger('mousedown')
    await settle()
    await wrapper.find('form').trigger('submit')
    await settle()
    const post = calls.find((c) => c.method === 'POST' && c.path === '/api/sessions')!
    expect(JSON.parse(post.body!)).toEqual({ agentId: 'A1', cwd: 'D:\\work\\repo', text: '' })
  })

  it('new conversation starts without a first message', async () => {
    answer(LIST, { status: 200, body: { sessions: [] } })
    answer('POST /api/sessions', { status: 201, body: sessionOf('S9', { title: '' }) })
    answer('GET /api/sessions/S9/items', 'pending')
    await openNew()
    const start = () => wrapper.find('[data-test=start-conversation]')

    // An agent (picked already) and a folder are all it needs.
    expect(start().attributes('disabled')).toBeDefined()
    await folderIs('/w')
    expect(start().attributes('disabled')).toBeUndefined()
    await wrapper.find('form').trigger('submit')
    await settle()
    const posts = calls.filter((c) => c.method === 'POST' && c.path === '/api/sessions')
    expect(posts).toHaveLength(1)
    expect(JSON.parse(posts[0]!.body!)).toEqual({ agentId: 'A1', cwd: '/w', text: '' })
    expect(dialog().exists()).toBe(false)
    expect(router.currentRoute.value.path).toBe('/sessions/S9')
  })

  describe('recent folders (PRD-36)', () => {
    const recent = (agent: string, ...paths: string[]) =>
      answer(`GET /api/agents/${agent}/recent-folders`, {
        status: 200,
        body: { folders: paths.map((path) => ({ path })) },
      })
    /** The earlier conversations of `agent` in `cwd`: none. */
    const noEarlier = (agent: string, cwd: string) =>
      answer(`GET /api/agents/${agent}/existing-sessions?cwd=${encodeURIComponent(cwd)}`, {
        status: 200,
        body: { sessions: [] },
      })
    const recentCalls = () => calls.filter((c) => c.path.includes('/recent-folders'))
    const expanded = () => folder().attributes('aria-expanded')
    const recentNames = () =>
      wrapper
        .findAll('#new-conversation-folder-list [data-test=recent-folder-name]')
        .map((n) => n.text())
    const recentPaths = () =>
      wrapper
        .findAll('#new-conversation-folder-list [data-test=recent-folder]')
        .map((o) => {
          const name = o.find('[data-test=recent-folder-name]').text()
          const parent = o.find('[data-test=recent-folder-parent]')
          return parent.exists() ? `${parent.text().replace(/\/$/, '')}/${name}` : name
        })

    /** Picks agent `i` of the Agent menu: 0 is work (A1), 4 is job (A5). */
    async function toAgent(i: number) {
      await wrapper.find('#new-conversation-agent').trigger('keydown', { key: 'ArrowDown' })
      await settle()
      await wrapper.findAll('#new-conversation-agent-list [role=option]')[i]!.trigger('mousedown')
      await settle()
    }

    /** Opens the folder's list with a click; answers whether it opened. */
    async function clickFolder() {
      await folder().trigger('click')
      await settle()
      return expanded() === 'true'
    }

    it("new conversation fills in the agent's last folder", async () => {
      recent('A1', '/w', '/x')
      answer(LIST, { status: 200, body: { sessions: [found('X1', 'First', 1765000000)] } })
      await openNew()
      expect(recentCalls().map((c) => `${c.method} ${c.path}`)).toEqual([
        'GET /api/agents/A1/recent-folders',
      ])
      expect(folder().element.value).toBe('/w')
      // Listed straight away.
      expect(listCalls().map((c) => c.path)).toEqual([LIST.slice(4)])
      expect((await optionsOf('new-conversation-pick')).map((o) => o.text)).toHaveLength(2)

      expect(await clickFolder()).toBe(true)
      expect(recentPaths()).toEqual(['/w', '/x'])
    })

    it('an agent without folders leaves the field empty', async () => {
      await openNew()
      expect(recentCalls()).toHaveLength(1)
      expect(folder().element.value).toBe('')
      expect(folder().attributes('placeholder')).toBe('Absolute path')
      expect(listCalls()).toHaveLength(0)
      expect(await clickFolder()).toBe(false)
      expect(recentNames()).toEqual([])
    })

    it('the old remembered folder is not used', async () => {
      const KEY = 'alweice-hub.lastWorkingFolder'
      localStorage.setItem(KEY, '/old')
      try {
        answer(LIST, { status: 200, body: { sessions: [] } })
        answer('POST /api/sessions', { status: 201, body: sessionOf('S9') })
        answer('GET /api/sessions/S9/items', 'pending')
        await openNew()
        expect(folder().element.value).toBe('')
        await folderIs('/w')
        await wrapper.find('form').trigger('submit')
        await settle()
        expect(router.currentRoute.value.path).toBe('/sessions/S9')
        expect(localStorage.getItem(KEY)).toBe('/old')
      } finally {
        localStorage.removeItem(KEY)
      }
    })

    it('a late list does not replace what was typed', async () => {
      const slow = later()
      answer('GET /api/agents/A1/recent-folders', slow.reply)
      await openNew()
      await typeFolder('/typed')
      await settle()
      slow.give({ status: 200, body: { folders: [{ path: '/w' }] } })
      await settle()
      expect(folder().element.value).toBe('/typed')
      expect(listCalls().filter((c) => c.path.includes('cwd=%2Fw'))).toEqual([])
    })

    it('a folder that is gone says so as before', async () => {
      recent('A1', '/gone')
      answer(
        'GET /api/agents/A1/existing-sessions?cwd=%2Fgone',
        error(400, 'CWD_NOT_FOUND', "/gone doesn't exist or isn't a folder."),
      )
      await openNew()
      expect(folder().element.value).toBe('/gone')
      expect(status().text()).toBe("/gone doesn't exist or isn't a folder.")
    })

    it('switching agents follows the new agent until the field is touched', async () => {
      recent('A1', '/w')
      recent('A5', '/j')
      noEarlier('A1', '/w')
      noEarlier('A5', '/j')
      await openNew()
      expect(folder().element.value).toBe('/w')

      await toAgent(4)
      expect(folder().element.value).toBe('/j')
      expect(listCalls().at(-1)!.path).toBe('/api/agents/A5/existing-sessions?cwd=%2Fj')
      expect(await clickFolder()).toBe(true)
      expect(recentPaths()).toEqual(['/j'])
      await folder().trigger('blur')

      await toAgent(0)
      expect(folder().element.value).toBe('/w')
      expect(await clickFolder()).toBe(true)
      expect(recentPaths()).toEqual(['/w'])
      await folder().trigger('blur')

      recent('A5')
      await toAgent(4)
      expect(folder().element.value).toBe('')
      expect(await clickFolder()).toBe(false)
      expect(recentNames()).toEqual([])
      await folder().trigger('blur')

      // While the new agent's list is on its way, not the last agent's folder.
      recent('A5', '/j')
      await toAgent(0)
      await toAgent(4)
      expect(folder().element.value).toBe('/j')
      const slow = later()
      answer('GET /api/agents/A1/recent-folders', slow.reply)
      await toAgent(0)
      expect(folder().element.value).toBe('')
      slow.give({ status: 200, body: { folders: [{ path: '/w' }] } })
      await settle()
      expect(folder().element.value).toBe('/w')
    })

    it('a touched field stays when switching agents', async () => {
      recent('A1', '/w')
      recent('A5', '/j')
      for (const cwd of ['/w', '/t', '/', '/w/pasted']) {
        noEarlier('A1', cwd)
        noEarlier('A5', cwd)
      }
      answer('GET /api/dirs?path=%2Fw', {
        status: 200,
        body: { path: '/w', parent: '/', dirs: [], roots: ['/'] },
      })
      const touches: [string, () => Promise<void>, string][] = [
        ['typed', () => typeFolder('/t'), '/t'],
        ['deleted', () => typeFolder('/'), '/'],
        ['pasted', () => typeFolder('/w/pasted'), '/w/pasted'],
        [
          'picked from the list, the same folder',
          async () => {
            await clickFolder()
            await wrapper.findAll('#new-conversation-folder-list [role=option]')[0]!.trigger(
              'mousedown',
            )
            await settle()
          },
          '/w',
        ],
        [
          'picked in the folder picker, the same folder',
          async () => {
            await wrapper.find('[data-test=browse-working-folder]').trigger('click')
            await settle()
            await wrapper.find('[data-test=folder-pick]').trigger('click')
            await settle()
            expect(dialogs()).toHaveLength(1)
          },
          '/w',
        ],
      ]
      await openNew()
      for (const [how, touch, value] of touches) {
        closeDialog()
        await settle()
        openNewConversation()
        await settle()
        expect(folder().element.value, how).toBe('/w')
        await touch()
        await settle()
        await toAgent(4)
        expect(wrapper.find('#new-conversation-agent').text(), how).toBe('job')
        expect(folder().element.value, how).toBe(value)
      }
    })

    it('looking without picking is not touching', async () => {
      recent('A1', '/w')
      recent('A5', '/j')
      noEarlier('A1', '/w')
      noEarlier('A5', '/j')
      answer('GET /api/dirs?path=%2Fw', {
        status: 200,
        body: { path: '/w', parent: '/', dirs: [], roots: ['/'] },
      })
      const looks: [string, () => Promise<void>][] = [
        ['focused', () => folder().trigger('focus')],
        ['clicked', () => folder().trigger('click')],
        ['Enter', () => folder().trigger('keydown', { key: 'Enter' })],
        [
          'the list opened and closed',
          async () => {
            expect(await clickFolder()).toBe(true)
            await folder().trigger('keydown', { key: 'Escape' })
            expect(expanded()).toBe('false')
          },
        ],
        [
          'the folder picker opened and cancelled',
          async () => {
            await wrapper.find('[data-test=browse-working-folder]').trigger('click')
            await settle()
            const cancel = dialogs()[1]!
              .findAll('button')
              .find((b) => b.text() === 'Cancel')!
            await cancel.trigger('click')
            await settle()
            expect(dialogs()).toHaveLength(1)
          },
        ],
      ]
      await openNew()
      for (const [how, look] of looks) {
        closeDialog()
        await settle()
        openNewConversation()
        await settle()
        expect(folder().element.value, how).toBe('/w')
        await look()
        await settle()
        await folder().trigger('blur')
        await toAgent(4)
        expect(folder().element.value, how).toBe('/j')
      }
    })

    it('picking a recent folder lists its conversations', async () => {
      recent('A1', '/w', '/x')
      noEarlier('A1', '/w')
      noEarlier('A1', '/x')
      await openNew()
      expect(await clickFolder()).toBe(true)
      await wrapper.findAll('#new-conversation-folder-list [role=option]')[1]!.trigger('mousedown')
      await settle()
      expect(folder().element.value).toBe('/x')
      expect(expanded()).toBe('false')
      expect(listCalls().at(-1)!.path).toBe('/api/agents/A1/existing-sessions?cwd=%2Fx')
    })

    it('an unreadable list is an empty one', async () => {
      answer('POST /api/sessions', 'pending')
      await openNew()
      for (const reply of [
        error(500, 'INTERNAL', 'x'),
        error(404, 'AGENT_NOT_FOUND', 'Agent not found.'),
        'network-error' as const,
      ]) {
        const what = JSON.stringify(reply)
        closeDialog()
        await settle()
        calls.length = 0
        answer('GET /api/agents/A1/recent-folders', reply)
        openNewConversation()
        await settle()
        expect(recentCalls(), what).toHaveLength(1)
        expect(folder().element.value, what).toBe('')
        expect(await clickFolder(), what).toBe(false)
        expect(dialog().find('[role=alert]').exists(), what).toBe(false)
        expect(session.phase, what).toBe('ready')

        await typeFolder('/w')
        await wrapper.find('form').trigger('submit')
        await settle()
        const post = calls.find((c) => c.method === 'POST' && c.path === '/api/sessions')
        expect(post, what).toBeDefined()
        expect(JSON.parse(post!.body!)).toEqual({ agentId: 'A1', cwd: '/w', text: '' })
      }
    })

    it('an answer for another agent is dropped', async () => {
      const slow = later()
      answer('GET /api/agents/A1/recent-folders', slow.reply)
      recent('A5', '/j')
      noEarlier('A5', '/j')
      await openNew()
      await toAgent(4)
      expect(folder().element.value).toBe('/j')
      slow.give({ status: 200, body: { folders: [{ path: '/w' }] } })
      await settle()
      expect(folder().element.value).toBe('/j')
      expect(await clickFolder()).toBe(true)
      expect(recentPaths()).toEqual(['/j'])
    })
  })

  it('new conversation picks the default agent first', async () => {
    // The default agent when it is ready.
    answer('GET /api/agents', { ...AGENTS, body: { ...AGENTS.body, defaultAgentId: 'A5' } })
    await signedInWith()
    openNewConversation()
    await settle()
    expect(wrapper.find('#new-conversation-agent').text()).toBe('job')
    closeDialog()
    await settle()

    // Not ready: the first agent that is.
    answer('GET /api/agents', { ...AGENTS, body: { ...AGENTS.body, defaultAgentId: 'A2' } })
    openNewConversation()
    await settle()
    expect(wrapper.find('#new-conversation-agent').text()).toBe('work')
    closeDialog()
    await settle()

    // None set: the first agent that is ready.
    answer('GET /api/agents', { ...AGENTS, body: { ...AGENTS.body, defaultAgentId: null } })
    openNewConversation()
    await settle()
    expect(wrapper.find('#new-conversation-agent').text()).toBe('work')
  })

  it('new conversation picks the working folder in the folder picker', async () => {
    answer('GET /api/dirs?path=', {
      status: 200,
      body: { path: '/h', parent: '/', dirs: ['w', 'x'], roots: ['/'] },
    })
    answer('GET /api/dirs?path=%2Fh%2Fw', {
      status: 200,
      body: { path: '/h/w', parent: '/h', dirs: [], roots: ['/'] },
    })
    answer('GET /api/agents/A1/existing-sessions?cwd=%2Fh%2Fw', {
      status: 200,
      body: { sessions: [found('X1', 'First', 1765000000)] },
    })
    await openNew()
    await wrapper.find('[data-test=browse-working-folder]').trigger('click')
    await settle()
    expect(dialogs()).toHaveLength(2)
    await wrapper.findAll('[data-test=folder-entry]')[0]!.trigger('click')
    await settle()
    await wrapper.find('[data-test=folder-pick]').trigger('click')
    await settle()

    // Filled in and listed, as when leaving the field.
    expect(dialogs()).toHaveLength(1)
    expect(folder().element.value).toBe('/h/w')
    expect(listCalls().map((c) => c.path)).toEqual([
      '/api/agents/A1/existing-sessions?cwd=%2Fh%2Fw',
    ])
    expect((await optionsOf('new-conversation-pick')).map((o) => o.text)).toHaveLength(2)
  })
})

describe('opening the dialogs', () => {
  it('ui opens the new dialogs', async () => {
    answer('GET /api/agents', agentsReply(agentOf()))
    answer('GET /api/agents/A1/existing-sessions?cwd=D%3A%5Cwork%5Crepo', {
      status: 200,
      body: { sessions: [] },
    })
    await signedInWith(sessionOf('S1', { cwd: 'D:\\work\\repo' }))
    const aside = () => wrapper.find('aside')

    // The + at the top: New conversation, nothing filled in.
    await aside().find('[data-test=new-session]').trigger('click')
    await settle()
    expect(title()).toBe('New conversation')
    expect(ui.dialog).toBe('newConversation')
    expect(wrapper.find<HTMLInputElement>('#new-conversation-folder').element.value).toBe('')
    closeDialog()
    await settle()

    // A folder's +: the same dialog, with the folder.
    await aside().find('[data-test=new-in-folder]').trigger('click')
    await settle()
    expect(title()).toBe('New conversation')
    expect(wrapper.find<HTMLInputElement>('#new-conversation-folder').element.value).toBe(
      'D:\\work\\repo',
    )
    closeDialog()
    await settle()

    // Agent settings, from the sidebar: a dialog over the page, the address stays.
    await aside().find('[data-test=agent-settings]').trigger('click')
    await settle()
    expect(title()).toBe('Agent settings')
    expect(wrapper.find('[data-test=add-form]').exists()).toBe(true)
    expect(router.currentRoute.value.path).toBe('/')
    closeDialog()
    await settle()

    // The empty state without agents opens Agent settings too, not a page.
    answer('GET /api/agents', agentsReply())
    wrapper.unmount()
    await signedInWith()
    expect(wrapper.find('[data-test=empty-title]').text()).toBe('No agents registered yet')
    await wrapper.find('[data-test=empty-action]').trigger('click')
    await settle()
    expect(dialogs()).toHaveLength(1)
    expect(title()).toBe('Agent settings')
    expect(router.currentRoute.value.path).toBe('/')
  })

  it('the old agents address opens agent settings', async () => {
    // Typed in: Agent settings over /.
    answer('GET /api/auth/state', state(true, true))
    await open('/agents')
    expect(router.currentRoute.value.path).toBe('/')
    expect(dialogs()).toHaveLength(1)
    expect(title()).toBe('Agent settings')
    expect(wrapper.find('[data-test=empty]').exists()).toBe(true)
    closeDialog()
    await settle()

    // Gone to from within the app.
    await router.push('/agents')
    await settle()
    expect(router.currentRoute.value.path).toBe('/')
    expect(title()).toBe('Agent settings')

    // Still a route of its own, not the catch-all's.
    const route = router.resolve('/agents')
    expect(route.matched).toHaveLength(1)
    expect(route.matched[0]!.path).toBe('/agents')
    expect(route.redirectedFrom).toBeUndefined()
    closeDialog()
    // Like loading the page again.
    wrapper.unmount()
    resetSession()
    resetSessions()

    // Signed out: to /login, and no dialog after signing in (nor the fingerprint question of
    // PRD-27: not usable at this address).
    const noPasskey = { device: { ...DEVICE, passkeyAvailable: 'use_localhost' as const } }
    answer('GET /api/auth/state', state(true, false), state(true, true, 1, noPasskey))
    answer('POST /api/auth/login', { status: 204 })
    await open('/agents')
    expect(router.currentRoute.value.path).toBe('/login')
    expect(ui.dialog).toBe('none')
    await wrapper.find('input[type=password]').setValue('pw')
    await wrapper.find('form').trigger('submit')
    await settle()
    expect(router.currentRoute.value.path).toBe('/')
    expect(dialog().exists()).toBe(false)
  })
})

describe("another machine's dialogs (PRD-33)", () => {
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
  const remote = (path: string) => `/api/machines/a/api${path}`

  /** Signed in on / with machine `a`; the calls made so far are forgotten. */
  async function signedInWithBox() {
    answer('GET /api/machines', { status: 200, body: { machines: [box], configHosts: [] } })
    answer(`GET ${remote('/sessions')}`, { status: 200, body: { sessions: [], seq: 0, run: 'Ra' } })
    answer(`GET ${remote('/agents')}`, agentsReply(agentOf('B1', { name: 'there' })))
    answer(`GET ${remote('/agent-kinds')}`, { status: 200, body: KINDS })
    answer(`GET ${remote('/agents/scan')}`, { status: 200, body: { clis: [], candidates: [] } })
    await signedInWith()
    calls.length = 0
  }
  /** The calls but the reports of use and locking, which are this browser's. */
  const asked = () =>
    calls
      .filter((c) => c.path !== '/api/activity' && c.path !== '/api/lock')
      .map((c) => `${c.method} ${c.path}`)

  it("agent settings reads and writes that machine's agents (V23)", async () => {
    answer(`POST ${remote('/agents')}`, { status: 201, body: agentOf('B2', { name: 'more' }) })
    await signedInWithBox()
    openAgentSettings('a')
    await settle()
    expect(ui.machine).toBe('a')
    expect(wrapper.findAll('[data-test=agent]').map((r) => r.text())).toEqual([
      expect.stringContaining('there'),
    ])
    const form = wrapper.find('[data-test=add-form]')
    await form.find('#add-name').setValue('more')
    await form.trigger('submit')
    await settle()
    expect(asked().length).toBeGreaterThan(0)
    expect(asked().filter((c) => !c.includes(' /api/machines/a/api/'))).toEqual([])
    expect(asked()).toContain(`POST ${remote('/agents')}`)
  })

  it("new conversation starts on that machine, picking from its folders (V23)", async () => {
    answer(`GET ${remote('/dirs?path=')}`, {
      status: 200,
      body: { path: '/home/u', parent: '/home', dirs: ['proj'], roots: ['/'] },
    })
    answer(`GET ${remote('/dirs?path=%2Fhome%2Fu%2Fproj')}`, {
      status: 200,
      body: { path: '/home/u/proj', parent: '/home/u', dirs: [], roots: ['/'] },
    })
    answer(`GET ${remote('/agents/B1/existing-sessions?cwd=%2Fhome%2Fu%2Fproj')}`, {
      status: 200,
      body: { sessions: [] },
    })
    answer(`POST ${remote('/sessions')}`, {
      status: 201,
      body: sessionOf('S9', { agentId: 'B1', cwd: '/home/u/proj', state: 'running' }),
    })
    answer(`GET ${remote('/sessions/S9/items')}`, 'pending')
    await signedInWithBox()
    openNewConversation({ machine: 'a' })
    await settle()
    await wrapper.find('[data-test=browse-working-folder]').trigger('click')
    await settle()
    await wrapper.findAll('[data-test=folder-entry]')[0]!.trigger('click')
    await settle()
    await wrapper.find('[data-test=folder-pick]').trigger('click')
    await settle()
    await wrapper.find('form').trigger('submit')
    await settle()

    expect(asked().filter((c) => !c.includes(' /api/machines/a/api/'))).toEqual([])
    expect(asked()).toEqual(
      expect.arrayContaining([
        `GET ${remote('/dirs?path=')}`,
        `GET ${remote('/dirs?path=%2Fhome%2Fu%2Fproj')}`,
        `POST ${remote('/sessions')}`,
      ]),
    )
    expect(router.currentRoute.value.path).toBe('/m/a/sessions/S9')
  })

  it("another machine's recent folders", async () => {
    answer(`GET ${remote('/agents/B1/recent-folders')}`, {
      status: 200,
      body: { folders: [{ path: '/home/u/proj' }] },
    })
    answer(`GET ${remote('/agents/B1/existing-sessions?cwd=%2Fhome%2Fu%2Fproj')}`, {
      status: 200,
      body: { sessions: [] },
    })
    await signedInWithBox()
    openNewConversation({ machine: 'a' })
    await settle()
    const folder = () => wrapper.find<HTMLInputElement>('#new-conversation-folder')
    expect(folder().element.value).toBe('/home/u/proj')
    expect(asked()).toContain(`GET ${remote('/agents/B1/recent-folders')}`)
    const elsewhere = asked().filter(
      (c) => c.includes('/recent-folders') && !c.includes(' /api/machines/a/api/'),
    )
    expect(elsewhere).toEqual([])
    expect(asked()).toContain(
      `GET ${remote('/agents/B1/existing-sessions?cwd=%2Fhome%2Fu%2Fproj')}`,
    )
    closeDialog()
    await settle()

    // That machine can't be reached: no folders, nothing said.
    answer(
      `GET ${remote('/agents/B1/recent-folders')}`,
      error(502, 'MACHINE_UNREACHABLE', "Can't reach this machine."),
    )
    openNewConversation({ machine: 'a' })
    await settle()
    expect(folder().element.value).toBe('')
    await folder().trigger('click')
    expect(folder().attributes('aria-expanded')).toBe('false')
    expect(dialog().find('[role=alert]').exists()).toBe(false)
    expect(session.phase).toBe('ready')
  })
})
