import { beforeEach, describe, expect, it } from 'vitest'
import type { Agent, MachineView, TerminalOptions } from '../src/api'
import { openNewConversation, ui, type NewPreset } from '../src/ui'
import {
  answer,
  aTerminal,
  calls,
  error,
  open,
  router,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

const ok = (body: unknown) => ({ status: 200, body })

const agent = (id: string, over: Partial<Agent> = {}): Agent => ({
  id,
  name: `agent ${id}`,
  kind: 'claude',
  kindName: 'Claude Code',
  isDefaultDir: true,
  dirPath: `/h/${id}`,
  status: 'ok',
  hint: null,
  ...over,
})
const SIGNED_OUT = agent('A2', { status: 'not_signed_in' })

const SHELLS = [
  { id: 'powershell', name: 'PowerShell' },
  { id: 'gitbash', name: 'Git Bash' },
]
const options = (over: Partial<TerminalOptions> = {}) =>
  ok({ shells: SHELLS, lastShell: 'gitbash', folders: [], ...over })

const BOX: MachineView = {
  id: 'a',
  name: 'box',
  target: 'wc@a',
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.21.0',
  remoteApi: 1,
  features: [],
}

const OPTIONS = 'GET /api/terminals/options'
const START = 'POST /api/terminals'

beforeEach(() => {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', ok({ agents: [agent('A1')] }))
  answer('GET /api/agents/A1/recent-folders', ok({ folders: [{ path: '/of-agent' }] }))
  answer(OPTIONS, options({ folders: [{ path: '/newest', used: 2 }, { path: '/older', used: 1 }] }))
})

async function openNew(preset?: NewPreset & { machine?: string }) {
  await open('/')
  openNewConversation(preset)
  await settle()
}

const byTest = (t: string) => wrapper.find(`[data-test=${t}]`)
const picked = () => wrapper.find('#new-conversation-agent').text()
const shell = () => wrapper.find('#new-conversation-shell')
const folder = () => wrapper.find<HTMLInputElement>('#new-conversation-folder')
const canStart = () => byTest('start-conversation').attributes('disabled') === undefined
const bodies = () =>
  calls.filter((c) => `${c.method} ${c.path}` === START).map((c) => JSON.parse(c.body!))
const optionsOf = (id: string) =>
  wrapper.findAll(`#${id}-list [role=option]`).map((o) => ({
    text: o.text(),
    disabled: o.attributes('aria-disabled') === 'true',
  }))

async function choose(id: string, text: string) {
  await wrapper.find(`#${id}`).trigger('click')
  await settle()
  const option = wrapper.findAll(`#${id}-list [role=option]`).find((o) => o.text() === text)!
  await option.trigger('mousedown')
  await settle()
}
const toTerminal = () => choose('new-conversation-agent', 'Terminal')

async function start() {
  await wrapper.get('form').trigger('submit')
  await settle()
}

describe('starting a terminal', () => {
  it('picks Terminal below the agents, a shell and a folder, and opens its tab', async () => {
    await openNew()
    expect(optionsOf('new-conversation-agent')).toEqual([
      { text: 'agent A1', disabled: false },
      { text: 'Terminal', disabled: false },
    ])
    expect(shell().exists()).toBe(false)
    expect(folder().element.value).toBe('/of-agent')

    await toTerminal()
    expect(wrapper.find('#new-conversation-shell-label').text()).toBe('Shell')
    expect(shell().text()).toBe('Git Bash')
    expect(folder().element.value).toBe('/newest')
    await folder().trigger('click')
    expect(wrapper.findAll('[data-test=recent-folder-name]').map((n) => n.text())).toEqual([
      'newest',
      'older',
    ])

    await choose('new-conversation-shell', 'PowerShell')
    answer(START, { status: 201, body: aTerminal('T1', { cwd: '/newest' }) })
    await start()
    expect(bodies()).toEqual([{ shell: 'powershell', cwd: '/newest' }])
    expect(ui.dialog).toBe('none')
    expect(router.currentRoute.value.path).toBe('/terminals/T1')
    expect(wrapper.get('[data-test=sidebar]').find('[href="/terminals/T1"]').exists()).toBe(true)
  })

  it('keeps a typed folder when the choice changes', async () => {
    await openNew()
    await folder().setValue('/typed')
    await toTerminal()
    expect(folder().element.value).toBe('/typed')
  })

  it('shows no shells to pick from when there is one', async () => {
    answer(OPTIONS, options({ shells: [{ id: 'login', name: 'bash' }], lastShell: null }))
    await openNew()
    await toTerminal()
    expect(shell().exists()).toBe(false)
    await folder().setValue('/w')
    answer(START, 'pending')
    await start()
    expect(bodies()).toEqual([{ shell: 'login', cwd: '/w' }])
    expect(canStart()).toBe(false)
    await start()
    expect(bodies()).toHaveLength(1)
  })

  it.each([
    ['no agent is ready', [SIGNED_OUT]],
    ['there is no agent', []],
  ])('is what the dialog begins with when %s', async (_name, agents) => {
    answer('GET /api/agents', ok({ agents }))
    await openNew()
    expect(picked()).toBe('Terminal')
    expect(folder().element.value).toBe('/newest')
    expect(canStart()).toBe(true)
  })

  it.each([
    [400, 'FOLDER_NOT_FOUND', "That folder doesn't exist."],
    [422, 'TERMINAL_START_FAILED', "Couldn't start the shell: boom"],
  ])('says why it did not start, and keeps what was typed (%s %s)', async (status, code, message) => {
    await openNew()
    await toTerminal()
    await folder().setValue('/typed')
    answer(START, error(status, code, message))
    await start()
    expect(byTest('start-error').text()).toBe(message)
    expect(folder().element.value).toBe('/typed')
    expect(shell().text()).toBe('Git Bash')
    expect(canStart()).toBe(true)
  })

  it('reads the shells again when the shell is not there any more', async () => {
    await openNew()
    await toTerminal()
    await folder().setValue('/typed')
    answer(START, error(400, 'SHELL_NOT_FOUND', "That shell isn't available on this machine."))
    const left = [SHELLS[0]!, { id: 'cmd', name: 'Command Prompt' }]
    answer(OPTIONS, options({ shells: left }))
    await start()
    expect(byTest('start-error').text()).toBe("That shell isn't available on this machine.")
    expect(shell().text()).toBe('PowerShell')
    expect(folder().element.value).toBe('/typed')
  })

  it('cannot start when the shells cannot be read, and says so', async () => {
    answer(OPTIONS, error(500, 'INTERNAL', 'x'))
    await openNew()
    await toTerminal()
    await folder().setValue('/w')
    expect(byTest('shells-error').text()).toBe("Couldn't read the shells of this machine.")
    expect(canStart()).toBe(false)
    await choose('new-conversation-agent', 'agent A1')
    expect(byTest('shells-error').exists()).toBe(false)
    expect(canStart()).toBe(true)
  })

  it('needs a newer Hub on another machine; its agents work as before', async () => {
    answer('GET /api/machines', ok({ machines: [BOX], configHosts: [] }))
    answer('GET /api/machines/a/api/sessions', ok({ sessions: [], seq: 0, run: 'Ra' }))
    answer('GET /api/machines/a/api/agents', ok({ agents: [agent('B1')] }))
    await openNew({ machine: 'a', terminal: true, cwd: '/w' })
    expect(picked()).toBe('agent B1')
    expect(optionsOf('new-conversation-agent').at(-1)).toEqual({ text: 'Terminal', disabled: true })
    expect(byTest('terminals-outdated').text()).toBe(
      'box runs Hub 0.21.0. Update it in Machines to use terminals there.',
    )
    expect(canStart()).toBe(true)
  })

  it("is offered with its folder by the folder's + in the sidebar", async () => {
    const cwd = '/only/terminals'
    answer('GET /api/terminals', ok({ terminals: [aTerminal('T1', { cwd })] }))
    await open('/')
    await wrapper.get('[data-test=new-in-folder]').trigger('click')
    await settle()
    expect(folder().element.value).toBe(cwd)
    expect(folder().attributes('readonly')).toBeDefined()
    await toTerminal()
    expect(folder().element.value).toBe(cwd)
    answer(START, 'pending')
    await start()
    expect(bodies()).toEqual([{ shell: 'gitbash', cwd }])
  })
})
