import { beforeEach, describe, expect, it } from 'vitest'
import type { Session } from '../src/api'
import { closeDialog, ui } from '../src/ui'
import {
  answer,
  calls,
  error,
  later,
  open,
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
    ui.dialog = 'agentSettings'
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

    ui.dialog = 'agentSettings'
    await settle()
    dialog().element.dispatchEvent(new Event('cancel', { cancelable: true }))
    await settle()
    expect(dialog().exists()).toBe(false)

    ui.dialog = 'agentSettings'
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
    ui.dialog = 'agentSettings'
    await settle()
    expect(wrapper.find('[data-test=scan-failed]').text()).toBe(
      "Can't reach Alweice Hub. Is it running? Start it with alweice-hub start.",
    )
    closeDialog()
    await settle()

    // Nothing found.
    answer('GET /api/agents/scan', { status: 200, body: { clis: [], candidates: [] } })
    ui.dialog = 'agentSettings'
    await settle()
    expect(wrapper.find('[data-test=no-cli]').text()).toBe(
      'No supported agent was found on this machine (Claude Code, Antigravity CLI). Install one, then scan again.',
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
