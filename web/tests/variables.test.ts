// The variables of a machine's agents (PRD-68), without the page: pasted lines, reading, saving,
// deleting and the changes of others.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { effectScope } from 'vue'
import { session } from '../src/session'
import { texts } from '../src/texts'
import { readLines, useVariables } from '../src/variables'
import { openEvents } from './file-tab-helpers'
import { calls, error, useFakeCore } from './harness'
import { arrive } from './prompts-helpers'
import { agentOf, fakeVariables, resync, type Route, variablesChanged } from './variables-helpers'

useFakeCore()

const stops: (() => void)[] = []
afterEach(() => {
  vi.useRealTimers()
  for (const stop of stops.splice(0)) stop()
})

/** The page of `m` is shown; how it goes. */
function show(m = 'local') {
  const scope = effectScope()
  const stop = () => scope.stop()
  stops.push(stop)
  return { page: scope.run(() => useVariables(m))!, stop }
}
const AGENTS = () => [agentOf('A1'), agentOf('A2')]
const TOKEN = { name: 'TOKEN', agent: null, value: 's3cret' }

async function start(m = 'local') {
  session.phase = 'ready'
  session.signedIn = true
  openEvents()
  const core = fakeVariables(AGENTS(), [TOKEN], m)
  const { page, stop } = show(m)
  await arrive()
  return { core, page, stop }
}
const names = (page: ReturnType<typeof useVariables>) => page.variables.map(({ name }) => name)
const reads = (core: ReturnType<typeof fakeVariables>) => core.sent('list').length

describe('pasted lines', () => {
  it.each<[string, string, Record<string, string>]>([
    ['either line ending', 'A=1\r\nB=2\nC=3', { A: '1', B: '2', C: '3' }],
    ['nothing to read', '\n  \t\r\n# A=1\n  # B=2\n', {}],
    ['a second "="', 'A=b=c', { A: 'b=c' }],
    ['spaces', ' A = b ', { A: ' b ' }],
    ['quotes', 'A="x"', { A: '"x"' }],
    ['a "#" in the value', 'A=#x', { A: '#x' }],
    ['an empty value', 'A=', { A: '' }],
    ['the same name twice', 'A=1\nB=2\nA=3', { A: '3', B: '2' }],
    ['a lone return in the value', 'A=1\r2', { A: '1\r2' }],
  ])('%s (V1)', (_, text, expected) => {
    const { items, problems } = readLines(text)
    expect(Object.fromEntries(items.map(({ name, value }) => [name, value]))).toEqual(expected)
    expect(items).toHaveLength(Object.keys(expected).length)
    expect(problems).toEqual([])
  })

  it('that cannot be saved, by their number, beside those that can (V2)', () => {
    const text = [
      '# comment',
      'no equals sign',
      '',
      ' =x',
      'A\0B=1',
      'A\rB=1',
      'C=\0',
      `D=${'x'.repeat(32_000)}`,
      `E=${'x'.repeat(31_999)}`,
      `F=${'😀'.repeat(16_000)}`,
      'G=1',
    ].join('\n')
    const { items, problems } = readLines(text)
    expect(items.map(({ name }) => name)).toEqual(['E', 'G'])
    expect(problems).toEqual([
      { line: 2, reason: 'there is no "="' },
      { line: 4, reason: 'there is no name' },
      { line: 5, reason: "it has a character that can't be used" },
      { line: 6, reason: "it has a character that can't be used" },
      { line: 7, reason: "it has a character that can't be used" },
      { line: 8, reason: 'it is longer than 32,000 characters' },
      { line: 10, reason: 'it is longer than 32,000 characters' },
    ])
  })
})

describe('the list', () => {
  it('is read once shown (V3)', async () => {
    session.phase = 'ready'
    const core = fakeVariables(AGENTS(), [TOKEN, { ...TOKEN, agent: 'A2' }])
    const { page } = show()
    expect([page.loading, page.loadError, page.variables]).toEqual([true, null, []])
    await arrive()
    expect([page.loading, page.loadError, page.busy]).toEqual([false, null, false])
    expect(page.variables).toEqual([{ name: 'TOKEN', shared: true, own: ['A2'] }])
    expect(page.agents).toEqual(AGENTS())
    expect(reads(core)).toBe(1)
  })

  it.each<[string, Parameters<ReturnType<typeof fakeVariables>['fail']>[1], string]>([
    ['a 5xx', error(500, 'INTERNAL', 'The disk is gone.'), 'The disk is gone.'],
    ['an answer that says nothing', { status: 405 }, 'HTTP 405'],
    [
      'no answer',
      'network-error',
      "Can't reach Alweice Hub. Is it running? Start it with alweice-hub start.",
    ],
  ])('%s says why, and can be tried again (V3)', async (_, reply, why) => {
    session.phase = 'ready'
    const core = fakeVariables(AGENTS(), [TOKEN])
    core.fail('list', reply)
    const { page } = show()
    await arrive()
    expect([page.loading, page.loadError]).toEqual([false, why])
    expect(session.phase).toBe('ready')
    core.fail('list', null)
    page.retry()
    expect([page.loading, page.loadError]).toEqual([true, null])
    await arrive()
    expect([page.loading, page.loadError, names(page)]).toEqual([false, null, ['TOKEN']])
  })

  it('of another machine is asked of that machine (V3)', async () => {
    const { page } = await start('a')
    expect(names(page)).toEqual(['TOKEN'])
    const paths = calls.map(({ path }) => path).filter((path) => path.endsWith('/variables'))
    expect(paths).toEqual(['/api/machines/a/api/variables'])
  })

  it.each(['local', 'a'])('of %s is read again when that one changed (V4)', async (m) => {
    const { core, page } = await start(m)
    core.put({ ...TOKEN, name: 'URL' })
    variablesChanged(m === 'a' ? 'local' : 'a')
    resync(m === 'a' ? 'b' : 'a')
    await arrive()
    expect(reads(core)).toBe(1)
    variablesChanged(m)
    await arrive()
    expect(names(page)).toEqual(['TOKEN', 'URL'])
    resync(m)
    await arrive()
    expect(reads(core)).toBe(3)
    resync()
    await arrive()
    expect(reads(core)).toBe(4)
  })

  it('changed while it is read is read once more after that (V4)', async () => {
    const { core, page } = await start()
    const go = core.hold('list')
    variablesChanged()
    await arrive()
    core.put({ ...TOKEN, name: 'URL' })
    variablesChanged()
    variablesChanged()
    await arrive()
    expect(reads(core)).toBe(2)
    go()
    await arrive()
    expect(reads(core)).toBe(3)
    expect(names(page)).toEqual(['TOKEN', 'URL'])
  })

  it('is not read once the page is gone (V4)', async () => {
    const { core, stop } = await start()
    const go = core.hold('list')
    variablesChanged()
    variablesChanged()
    stop()
    go()
    variablesChanged()
    resync()
    await arrive()
    expect(reads(core)).toBe(2)
  })

  it('stays when it cannot be read again (V5)', async () => {
    const { core, page } = await start()
    core.fail('list', error(500, 'INTERNAL', 'No.'))
    variablesChanged()
    await arrive()
    expect(reads(core)).toBe(2)
    expect([page.loading, page.loadError, names(page)]).toEqual([false, null, ['TOKEN']])
  })
})

const UNREACHABLE = "Can't reach Alweice Hub. Is it running? Start it with alweice-hub start."
type Page = ReturnType<typeof useVariables>
const save = (page: Page) => page.set([{ name: 'URL', agent: null, value: 'x' }])
const drop = (page: Page) => page.remove('TOKEN', null)

describe('saving and deleting', () => {
  it('put the list of the answer in place, busy until then (V6)', async () => {
    const { core, page } = await start()
    const go = core.hold('set')
    const saving = save(page)
    await arrive()
    expect([page.busy, names(page)]).toEqual([true, ['TOKEN']])
    go()
    expect(await saving).toBeNull()
    expect([page.busy, names(page)]).toEqual([false, ['TOKEN', 'URL']])
    expect(await drop(page)).toBeNull()
    expect([page.busy, names(page)]).toEqual([false, ['URL']])
    expect(reads(core)).toBe(1)
  })

  it.each<[Route, (page: Page) => Promise<string | null>, string]>([
    ['set', save, "Couldn't save: "],
    ['remove', drop, "Couldn't delete it: "],
  ])('%s: why it failed, and what is there after no answer (V6)', async (route, act, begins) => {
    const { core, page } = await start()
    core.fail(route, error(400, 'BAD_NAME', 'a name can’t be that'))
    expect(await act(page)).toBe(`${begins}a name can’t be that`)
    core.fail(route, error(500, 'INTERNAL', 'the disk is full'))
    expect(await act(page)).toBe(`${begins}the disk is full`)
    await arrive()
    expect([session.phase, page.busy, reads(core)]).toEqual(['ready', false, 1])

    core.fail(route, null)
    core.loseAnswers(true)
    expect(await act(page)).toBe(`${begins}${UNREACHABLE}`)
    await arrive()
    expect(reads(core)).toBe(2)
    expect(names(page)).toEqual(route === 'set' ? ['TOKEN', 'URL'] : [])
  })

  it('another machine without an answer: says so, and is read again (V6)', async () => {
    const { core, page } = await start('a')
    core.loseAnswers(true)
    expect(await save(page)).toBe(`Couldn't save: ${texts.machineUnreachable}`)
    await arrive()
    expect(names(page)).toEqual(['TOKEN', 'URL'])
  })

  it('too much at once is all that is said (V6)', async () => {
    const { core, page } = await start()
    core.fail('set', { status: 413 })
    expect(await save(page)).toBe('This is too much to save at once.')
  })

  it('names each agent it could not be deleted from (V6)', async () => {
    const { core, page } = await start()
    core.failRemovals({ agent: 'A1', message: 'locked' })
    expect(await drop(page)).toBe("Couldn't delete it from a1: locked")
    core.failRemovals({ agent: 'A1', message: 'locked' }, { agent: 'A2', message: 'not TOML' })
    expect(await drop(page)).toBe(
      "Couldn't delete it from a1: locked\nCouldn't delete it from a2: not TOML",
    )
    expect(names(page)).toEqual(['TOKEN'])
  })

  it('send what the core takes (V7)', async () => {
    const { page } = await start()
    calls.length = 0
    await page.set([TOKEN, { ...TOKEN, agent: 'A1' }])
    await page.valueOf('TOKEN', null)
    await page.valueOf('TOKEN', 'A1')
    await page.remove('TOKEN', 'A1')
    await page.remove('TOKEN', null)
    expect(calls.map(({ method, path, body }) => [method, path, JSON.parse(body!)])).toEqual([
      ['PUT', '/api/variables', { set: [TOKEN, { ...TOKEN, agent: 'A1' }] }],
      ['POST', '/api/variables/value', { name: 'TOKEN', agent: null }],
      ['POST', '/api/variables/value', { name: 'TOKEN', agent: 'A1' }],
      ['POST', '/api/variables/remove', { name: 'TOKEN', agent: 'A1' }],
      ['POST', '/api/variables/remove', { name: 'TOKEN', agent: null }],
    ])
  })

  it.each<[string, string, number, (page: Page) => Promise<unknown>]>([
    ['set', 'local', 40, save],
    ['remove', 'local', 40, drop],
    ['value', 'local', 10, (page) => page.valueOf('TOKEN', null)],
    ['value', 'a', 40, (page) => page.valueOf('TOKEN', null)],
  ])('%s on %s waits %i seconds (V7)', async (route, m, seconds, act) => {
    const { core, page } = await start(m)
    core.fail(route as Route, 'pending')
    vi.useFakeTimers()
    let isOver = false
    void act(page).then(() => (isOver = true))
    await vi.advanceTimersByTimeAsync(seconds * 1000 - 1)
    expect(isOver).toBe(false)
    await vi.advanceTimersByTimeAsync(1)
    expect(isOver).toBe(true)
  })

  it('a list asked for before a save is over is dropped and read again (V8)', async () => {
    const { core, page } = await start()
    const go = core.hold('list')
    variablesChanged()
    await arrive()
    await save(page)
    expect(names(page)).toEqual(['TOKEN', 'URL'])
    const goAgain = core.hold('list')
    go()
    await arrive()
    expect(names(page)).toEqual(['TOKEN', 'URL'])
    goAgain()
    await arrive()
    expect(names(page)).toEqual(['TOKEN', 'URL'])
    expect(reads(core)).toBe(3)
  })

  it('a list that came during a save may be later than its answer: it is read again', async () => {
    const { core, page } = await start()
    const go = core.hold('set')
    const saving = save(page)
    await arrive()
    core.put({ ...TOKEN, name: 'LATER' })
    variablesChanged()
    await arrive()
    expect(names(page)).toEqual(['LATER', 'TOKEN', 'URL'])
    go()
    await saving
    await arrive()
    expect(names(page)).toEqual(['LATER', 'TOKEN', 'URL'])
  })
})

describe('one value', () => {
  it('is only given back (V9)', async () => {
    const { core, page } = await start()
    expect(await page.valueOf('TOKEN', null)).toEqual({ value: 's3cret' })
    expect(JSON.stringify(page)).not.toContain('s3cret')
    expect(await page.valueOf('TOKEN', 'A1')).toEqual({ error: 'This variable has no such value.' })
    core.fail('value', 'network-error')
    expect(await page.valueOf('TOKEN', null)).toEqual({ error: UNREACHABLE })
    expect(session.phase).toBe('ready')
  })
})
