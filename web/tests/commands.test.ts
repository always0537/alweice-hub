// The Hub's command list (PRD-21): how text typed is read as a command by the list, and when the
// list is read.
import { describe, expect, it } from 'vitest'
import { Unreachable, type CommandSpec } from '../src/api'
import { parseCommand, parseWebCommand, resetCommands, useCommands } from '../src/commands'
import { answer, calls, COMPACT, later, open, PLUGINS, RELOAD, RESUME, state, useFakeCore, wrapper } from './harness'

useFakeCore()

describe('parseCommand', () => {
  it('parse commands by the list', () => {
    const list = [COMPACT]
    expect(parseCommand('/compact', list)).toStrictEqual({ name: 'compact' })
    expect(parseCommand('/compact  keep the API design\n', list)).toStrictEqual({
      name: 'compact',
      args: 'keep the API design',
    })
    expect(parseCommand('/compact\nkeep x', list)).toStrictEqual({ name: 'compact', args: 'keep x' })
    expect(parseCommand('/compact\tkeep x', list)).toStrictEqual({ name: 'compact', args: 'keep x' })
    expect(parseCommand('/compact   ', list)).toStrictEqual({ name: 'compact' })
    for (const text of [' /compact', '/Compact', '/compactx', '/plan', 'compact', '', '/']) {
      expect(parseCommand(text, list), text).toBeNull()
    }
    expect(parseCommand('/compact', [])).toBeNull()
    expect(parseCommand('/compact', null)).toBeNull()

    // The rule is the list's, not any one command's.
    const plan: CommandSpec = { ...COMPACT, name: 'plan', label: 'Plan', noun: 'plan' }
    expect(parseCommand('/plan x', [plan])).toStrictEqual({ name: 'plan', args: 'x' })
    expect(parseCommand('/compact x', [plan])).toBeNull()
  })
})

describe('parseWebCommand', () => {
  it('by who runs it, not by name', () => {
    const list = [COMPACT, RESUME]
    expect(parseWebCommand('/resume', list)).toStrictEqual({ name: 'resume' })
    expect(parseWebCommand('/resume login page', list)).toStrictEqual({
      name: 'resume',
      args: 'login page',
    })
    expect(parseWebCommand('/compact', list)).toBeNull()
    expect(parseWebCommand('/resume', [{ ...RESUME, runs: 'agent' }])).toBeNull()
    for (const text of ['/resumex', ' /resume', '/Resume', 'resume', '']) {
      expect(parseCommand(text, list), text).toBeNull()
      expect(parseWebCommand(text, list), text).toBeNull()
    }
    expect(parseWebCommand('/resume', null)).toBeNull()
  })
})

describe('useCommands', () => {
  const reads = () => calls.filter((c) => c.path === '/api/commands')

  it('the command list loads once signed in', async () => {
    const { commands, error, load } = useCommands()
    answer('GET /api/auth/state', state(true, true))
    await open('/')
    expect(reads()).toHaveLength(1)
    expect(reads()[0]!.method).toBe('GET')
    expect(commands.value).toEqual([COMPACT])
    expect(error.value).toBe('')
    // Kept: not read again.
    expect(await load()).toEqual([COMPACT])
    expect(reads()).toHaveLength(1)

    resetCommands()
    expect(commands.value).toBeNull()
    expect(error.value).toBe('')
  })

  for (const failure of [{ status: 500 }, 'network-error'] as const) {
    it(`the command list loads once signed in: a failed read (${JSON.stringify(failure)}) is tried again`, async () => {
      const { commands, error, load } = useCommands()
      answer('GET /api/auth/state', state(true, true))
      answer('GET /api/commands', failure, { status: 200, body: { commands: [COMPACT] } })
      await open('/')
      expect(reads()).toHaveLength(1)
      expect(commands.value).toBeNull()
      expect(error.value).not.toBe('')
      // Read quietly: the app does not show "Can't reach".
      expect(wrapper.find('[data-test=unreachable]').exists()).toBe(false)

      expect(await load()).toEqual([COMPACT])
      expect(reads()).toHaveLength(2)
      expect(commands.value).toEqual([COMPACT])
      expect(error.value).toBe('')
    })
  }

  it('the command list loads once signed in: two loads at once share one read', async () => {
    const { commands, load } = useCommands()
    const reply = later()
    answer('GET /api/commands', reply.reply)
    const one = load()
    const two = load()
    expect(reads()).toHaveLength(1)
    reply.give({ status: 200, body: { commands: [COMPACT] } })
    expect(await one).toEqual([COMPACT])
    expect(await two).toEqual([COMPACT])
    expect(reads()).toHaveLength(1)
    expect(commands.value).toEqual([COMPACT])
  })

  it('the command list loads once signed in: a read under way when signed out is not kept', async () => {
    const { commands, load } = useCommands()
    const reply = later()
    answer('GET /api/commands', reply.reply)
    const read = load()
    resetCommands()
    reply.give({ status: 200, body: { commands: [COMPACT] } })
    await read
    expect(commands.value).toBeNull()
  })
})

describe('/plugins', () => {
  // The Hub of another machine can be too old to list it.
  it.each([
    ['listed', [COMPACT, RESUME, PLUGINS]],
    ['not listed', [COMPACT]],
  ])('is always the web app\'s: %s', (_, list) => {
    for (const parse of [parseCommand, parseWebCommand]) {
      expect(parse('/plugins', list)).toEqual({ name: 'plugins' })
      expect(parse('/plugins  jira \n', list)).toEqual({ name: 'plugins', args: 'jira' })
      expect(parse('/pluginsx', list)).toBeNull()
      expect(parse(' /plugins', list)).toBeNull()
      // Not before the list is read: whether it is the web app's is not asked then.
      expect(parse('/plugins', null)).toBeNull()
    }
  })
})

describe('/reload', () => {
  it.each([
    ['listed', [COMPACT, RESUME, PLUGINS, RELOAD]],
    ['not listed', [COMPACT, RESUME, PLUGINS]],
  ])('is always the web app\'s: %s', (_, list) => {
    for (const parse of [parseCommand, parseWebCommand]) {
      expect(parse('/reload', list)).toEqual({ name: 'reload' })
      expect(parse('/reload now', list)).toEqual({ name: 'reload', args: 'now' })
      for (const text of ['/reloadx', '/reload-plugins', ' /reload']) {
        expect(parse(text, list), text).toBeNull()
      }
      expect(parse('/reload', null)).toBeNull()
    }
  })
})

describe('useCommands joining a quiet read', () => {
  const reads = () => calls.filter((c) => c.path === '/api/commands')

  it('the command list loads once signed in: a send joining a quiet read that fails reads again', async () => {
    const { load } = useCommands()
    const first = later()
    answer('GET /api/commands', first.reply, { status: 200, body: { commands: [COMPACT] } })
    const quiet = load({ quiet: true })
    const loud = load()
    expect(reads()).toHaveLength(1)
    first.give({ status: 500 })
    await expect(quiet).rejects.toBeInstanceOf(Unreachable)
    expect(await loud).toEqual([COMPACT])
    expect(reads()).toHaveLength(2)
  })
})
