// The system prompts of a machine's agents (PRD-65), without the page: reading, what is typed, saving,
// and the changes of others.
import { afterEach, describe, expect, it } from 'vitest'
import { effectScope } from 'vue'
import { eventsState } from '../src/events'
import { machinesState } from '../src/machines'
import {
  clearPromptDrafts,
  PROMPT_DRAFTS_KEY,
  promptDraftsOf,
  savePromptDraft,
} from '../src/promptDrafts'
import { leftToUndo, type Prompts, usePrompts } from '../src/prompts'
import { session } from '../src/session'
import { filesChanged, openEvents } from './file-tab-helpers'
import { calls, error, useFakeCore } from './harness'
import { arrive, elsewhere, type FakeAgent, fakePrompts, hashOf } from './prompts-helpers'

useFakeCore()

const stops: (() => void)[] = []
afterEach(() => {
  for (const stop of stops.splice(0)) stop()
})

/** The page is shown; what it uses, and how it goes. */
function show(m = 'local') {
  const scope = effectScope()
  const stop = () => scope.stop()
  stops.push(stop)
  return { prompts: scope.run(() => usePrompts(m))!, stop }
}

async function start(...agents: FakeAgent[]) {
  session.phase = 'ready'
  session.signedIn = true
  machinesState.localOs = 'linux'
  openEvents()
  const core = fakePrompts(agents.length > 0 ? agents : [{ id: 'A1', content: 'one\ntwo\n' }])
  const { prompts, stop } = show()
  await arrive()
  return { core, prompts, stop }
}
const item = (prompts: Prompts, id = 'A1') => prompts.list.find((x) => x.id === id)!
/** What the page shows of an agent. */
const seen = (prompts: Prompts, id = 'A1') => {
  const { text, dirty, changedOutside } = item(prompts, id)
  return { text, dirty, changedOutside }
}
const clean = (text: string) => ({ text, dirty: false, changedOutside: false })
const typed = (text: string) => ({ text, dirty: true, changedOutside: false })
const draft = (id = 'A1', m = 'local') => promptDraftsOf(m).get(id)
const PATH = '/h/A1/CLAUDE.md'

describe('the list', () => {
  it('is read once shown, then has every agent (V9)', async () => {
    session.phase = 'ready'
    const core = fakePrompts([{ id: 'A1', content: '\uFEFFone\r\n' }, { id: 'A2', content: null }])
    const { prompts } = show()
    expect([prompts.loading, prompts.loadError, prompts.list]).toEqual([true, null, []])
    await arrive()
    expect([prompts.loading, prompts.loadError]).toEqual([false, null])
    expect(prompts.list.map((x) => [x.id, x.text])).toEqual([
      ['A1', 'one\n'],
      ['A2', ''],
    ])
    expect(core.reads()).toBe(1)
  })

  it.each<[string, Parameters<ReturnType<typeof fakePrompts>['failReads']>[0], string]>([
    ['a 5xx', error(500, 'INTERNAL', 'The disk is gone.'), 'The disk is gone.'],
    ['an older Hub', { status: 405 }, 'HTTP 405'],
  ])('%s says why, and can be tried again (V9)', async (_, reply, why) => {
    session.phase = 'ready'
    const core = fakePrompts([{ id: 'A1' }])
    core.failReads(reply)
    const { prompts } = show()
    await arrive()
    expect([prompts.loading, prompts.loadError]).toEqual([false, why])
    expect(session.phase).toBe('ready')
    core.failReads(null)
    prompts.retry()
    expect([prompts.loading, prompts.loadError]).toEqual([true, null])
    await arrive()
    expect([prompts.loading, prompts.loadError]).toEqual([false, null])
    expect(prompts.list).toHaveLength(1)
  })

  it('all that show a machine share one, followed until the last is gone', async () => {
    const { core, prompts, stop } = await start()
    const other = show()
    prompts.edit('A1', 'x')
    expect(seen(other.prompts)).toEqual(typed('x'))
    expect(core.reads()).toBe(1)
    stop()
    core.set('A1', 'new')
    filesChanged(PATH)
    await arrive()
    expect(core.reads()).toBe(2)
    other.stop()
    core.set('A1', 'newer')
    filesChanged(PATH)
    await arrive()
    expect(core.reads()).toBe(2)
  })
})

describe('what is typed', () => {
  it('is kept at once, and forgotten once it is what the file says (V10)', async () => {
    const { core, prompts } = await start()
    prompts.edit('A1', 'one\ntwo\n')
    expect(draft()).toBeUndefined()
    prompts.edit('A1', 'one!')
    expect(seen(prompts)).toEqual(typed('one!'))
    expect(draft()).toEqual({ text: 'one!', base: hashOf('one\ntwo\n') })
    prompts.edit('A1', 'one\ntwo\n')
    expect(seen(prompts)).toEqual(clean('one\ntwo\n'))
    expect(draft()).toBeUndefined()

    prompts.edit('A1', '')
    expect(seen(prompts)).toEqual(typed(''))
    prompts.revert('A1')
    expect(seen(prompts)).toEqual(clean('one\ntwo\n'))
    expect(draft()).toBeUndefined()
    expect(core.saves()).toEqual([])
  })

  it('is there again when the page is', async () => {
    const { prompts, stop } = await start()
    prompts.edit('A1', 'one!')
    stop()
    const again = show()
    await arrive()
    expect(seen(again.prompts)).toEqual(typed('one!'))
  })

  it('cannot be, in a file that cannot be read; a draft stays', async () => {
    savePromptDraft('local', 'A1', { text: 'mine', base: 'h' })
    const { prompts } = await start({ id: 'A1', state: 'unreadable', error: 'permission denied' })
    prompts.edit('A1', 'x')
    expect(seen(prompts)).toEqual(typed('mine'))
    expect(await prompts.save('A1')).toBeNull()
    expect(draft()).toEqual({ text: 'mine', base: 'h' })
  })
})

describe('saving', () => {
  it('writes the whole file over the one it was made of (V11)', async () => {
    const { core, prompts } = await start({ id: 'A1', content: '\uFEFFone\r\ntwo\nthree\r\n' })
    expect(await prompts.save('A1')).toBeNull()
    expect(core.saves()).toEqual([])
    prompts.edit('A1', 'one\ntwo\n3\n')
    const saving = prompts.save('A1')
    expect(prompts.busy).toBe('saving')
    expect(await saving).toBeNull()
    expect(prompts.busy).toBeNull()
    expect(core.saves()).toEqual([
      {
        id: 'A1',
        base: hashOf('\uFEFFone\r\ntwo\nthree\r\n'),
        content: '\uFEFFone\r\ntwo\n3\r\n',
      },
    ])
    expect(seen(prompts)).toEqual(clean('one\ntwo\n3\n'))
    expect(draft()).toBeUndefined()
  })

  it('a file that was not there is made', async () => {
    const { core, prompts } = await start({ id: 'A1', content: null })
    prompts.edit('A1', 'new')
    expect(await prompts.save('A1')).toBeNull()
    expect(core.saves()).toEqual([{ id: 'A1', base: null, content: 'new' }])
    expect(core.contentOf('A1')).toBe('new')
  })

  it.each<[string, Parameters<ReturnType<typeof fakePrompts>['failSaves']>[1], string]>([
    ['locked', error(403, 'PATH_LOCKED', 'Alweice Hub keeps its data there.'), 'Alweice Hub keeps its data there.'],
    ['a full disk', error(500, 'DISK_FULL', 'the disk is full'), 'the disk is full'],
    ['no answer', 'network-error', "Can't reach Alweice Hub. Is it running? Start it with alweice-hub start."],
  ])('%s: says why, and what is typed is still there (V11)', async (_, reply, why) => {
    const { core, prompts } = await start()
    prompts.edit('A1', 'one!')
    core.failSaves('A1', reply)
    expect(await prompts.save('A1')).toBe(why)
    expect(seen(prompts)).toEqual(typed('one!'))
    expect(draft()).toEqual({ text: 'one!', base: hashOf('one\ntwo\n') })
    expect(session.phase).toBe('ready')
    core.failSaves('A1', null)
    expect(await prompts.save('A1')).toBeNull()
  })

  it.each(['NOT_FOUND', 'FOLDER_MISSING'])('%s: the list is read again (V11)', async (code) => {
    const { core, prompts } = await start()
    prompts.edit('A1', 'one!')
    core.failSaves('A1', error(409, code, 'No.'))
    core.change('A1', { state: 'folder_missing' })
    expect(await prompts.save('A1')).toBe('No.')
    expect(item(prompts).state).toBe('folder_missing')
  })

  it('without an answer, but written: saved (V11)', async () => {
    const { core, prompts } = await start()
    prompts.edit('A1', 'one!')
    core.loseSaves('written')
    expect(await prompts.save('A1')).toBeNull()
    expect(seen(prompts)).toEqual(clean('one!'))
    expect(draft()).toBeUndefined()
  })

  it('over a file someone else changed to the same: saved; to another: not (V11)', async () => {
    const { core, prompts } = await start()
    prompts.edit('A1', 'one!')
    core.set('A1', 'one!')
    expect(await prompts.save('A1')).toBeNull()
    expect(seen(prompts)).toEqual(clean('one!'))

    prompts.edit('A1', 'mine')
    core.set('A1', 'theirs')
    expect(await prompts.save('A1')).toBe('the file has changed')
    expect(seen(prompts)).toEqual({ text: 'mine', dirty: true, changedOutside: true })
    expect(core.contentOf('A1')).toBe('theirs')
  })

  it.each<[string, 'written' | null]>([
    ['answered', null],
    ['not answered', 'written'],
  ])('typed in meanwhile: that is still to be saved (%s) (V12)', async (_, how) => {
    const { core, prompts } = await start()
    prompts.edit('A1', 'one!')
    core.loseSaves(how)
    const go = core.holdSaves()
    const saving = prompts.save('A1')
    prompts.edit('A1', 'one!!')
    go()
    expect(await saving).toBeNull()
    expect(seen(prompts)).toEqual(typed('one!!'))
    expect(draft()).toEqual({ text: 'one!!', base: hashOf('one!') })
    expect(core.contentOf('A1')).toBe('one!')
  })

  it.each(['edit', 'revert'] as const)('taken back meanwhile (%s): that is still to be saved (V12)', async (how) => {
    const { core, prompts } = await start()
    prompts.edit('A1', 'one!')
    const go = core.holdSaves()
    const saving = prompts.save('A1')
    if (how === 'edit') prompts.edit('A1', 'one\ntwo\n')
    else prompts.revert('A1')
    go()
    await saving
    expect(seen(prompts)).toEqual(typed('one\ntwo\n'))
    expect(draft()).toEqual({ text: 'one\ntwo\n', base: hashOf('one!') })
  })

  it('goes on when the page is left', async () => {
    const { core, prompts, stop } = await start()
    prompts.edit('A1', 'one!')
    const go = core.holdSaves()
    const saving = prompts.save('A1')
    stop()
    const again = show()
    await arrive()
    expect(again.prompts.busy).toBe('saving')
    go()
    expect(await saving).toBeNull()
    await arrive()
    expect(again.prompts.busy).toBeNull()
    expect(seen(again.prompts)).toEqual(clean('one!'))
    expect(draft()).toBeUndefined()
  })

  it('the agents that share the file show it too (V11)', async () => {
    const { core, prompts } = await start(
      { id: 'A1', content: 'old', linkTo: '/h/shared' },
      { id: 'A2', linkTo: '/h/shared' },
      { id: 'A3', content: 'old' },
    )
    const go = core.holdReads()
    prompts.edit('A1', 'new')
    await prompts.save('A1')
    expect(prompts.list.map((x) => x.text)).toEqual(['new', 'new', 'old'])
    expect(item(prompts, 'A2').hash).toBe(hashOf('new'))
    go()
  })
})

describe('changed by someone else', () => {
  it.each(['theirs', null])('to %j with nothing typed: it is shown (V13)', async (content) => {
    const { core, prompts } = await start()
    core.set('A1', content)
    filesChanged(PATH)
    await arrive()
    expect(seen(prompts)).toEqual(clean(content ?? ''))
  })

  it.each(['theirs', null])('to %j with something typed: that stays, until chosen (V13)', async (content) => {
    const { core, prompts } = await start()
    const change = async (to: string | null) => {
      core.set('A1', to)
      filesChanged(PATH)
      await arrive()
    }
    prompts.edit('A1', 'mine')
    await change(content)
    expect(seen(prompts)).toEqual({ text: 'mine', dirty: true, changedOutside: true })
    prompts.loadTheirs('A1')
    expect(seen(prompts)).toEqual(clean(content ?? ''))
    expect(draft()).toBeUndefined()

    prompts.edit('A1', 'mine again')
    await change('more of theirs')
    expect(await prompts.keepMine('A1')).toBeNull()
    expect(core.saves()).toEqual([
      { id: 'A1', base: hashOf('more of theirs'), content: 'mine again' },
    ])
    expect(seen(prompts)).toEqual(clean('mine again'))
  })

  it('to what is typed: saved (V13)', async () => {
    const { core, prompts } = await start()
    prompts.edit('A1', 'same')
    core.set('A1', 'same')
    filesChanged(PATH)
    await arrive()
    expect(seen(prompts)).toEqual(clean('same'))
    expect(draft()).toBeUndefined()
  })

  it('while the page was closed: what was typed is told so (V13)', async () => {
    savePromptDraft('local', 'A1', { text: 'mine', base: 'before' })
    const { prompts } = await start()
    expect(seen(prompts)).toEqual({ text: 'mine', dirty: true, changedOutside: true })
  })

  it('between the list and the first stat: read once more, and only then (V14)', async () => {
    const { core } = await start({ id: 'A1', content: 'one', size: 2, mtime: 5 })
    expect(core.reads()).toBe(2)
    filesChanged(PATH)
    await arrive()
    expect(core.reads()).toBe(2)
  })

  it.each<[string, string | null, boolean, number]>([
    ['there, as the list says', 'x', true, 1],
    ['not there, as the list says', null, false, 1],
    ['there now', 'x', false, 2],
    ['gone now', null, true, 2],
  ])('the file read instead is %s (V14)', async (_, content, overrides, reads) => {
    session.phase = 'ready'
    const core = fakePrompts([{ id: 'A1', instead: '/h/instead', overrides }])
    core.setFile('/h/instead', content)
    show()
    await arrive()
    expect(core.reads()).toBe(reads)
  })

  it('the files watched are those the list has now', async () => {
    const { core } = await start()
    const watched = () => {
      const last = calls.filter((c) => c.path === '/api/files/watch').at(-1)!
      return (JSON.parse(last.body!) as { paths: string[] }).paths.sort()
    }
    expect(watched()).toEqual([PATH])
    core.change('A1', { linkTo: '/real', instead: '/h/instead', overrides: false })
    core.setFile('/real', 'linked')
    core.set('A1', 'new')
    filesChanged(PATH)
    await arrive()
    expect(watched()).toEqual(['/h/A1/CLAUDE.md', '/h/instead', '/real'])
  })

  it('a reading that fails leaves what is shown', async () => {
    const { core, prompts } = await start()
    core.failReads(error(500, 'INTERNAL', 'No.'))
    core.set('A1', 'new')
    filesChanged(PATH)
    await arrive()
    expect(core.reads()).toBe(2)
    expect([prompts.loadError, item(prompts).text]).toEqual([null, 'one\ntwo\n'])
    expect(session.phase).toBe('ready')
  })
})

describe('readings and writes that cross', () => {
  it('one asked for before a save and answered after it is made again (V15)', async () => {
    const { core, prompts } = await start()
    const texts: string[] = []
    const go = core.holdReads()
    core.set('A1', 'one\ntwo\n')
    filesChanged(PATH)
    await arrive()
    expect(core.reads()).toBe(2)
    prompts.edit('A1', 'one!')
    await prompts.save('A1')
    texts.push(item(prompts).text)
    go()
    for (let i = 0; i < 20; i++) {
      await Promise.resolve()
      texts.push(item(prompts).text)
    }
    await arrive()
    expect(core.reads()).toBeGreaterThan(2)
    expect(new Set([...texts, item(prompts).text])).toEqual(new Set(['one!']))
  })

  it('one answered during a save is made again after it (V15)', async () => {
    const { core, prompts } = await start()
    prompts.edit('A1', 'one!')
    const go = core.holdSaves()
    const saving = prompts.save('A1')
    core.change('A1', { name: 'renamed' })
    core.set('A1', 'one\ntwo\n')
    filesChanged(PATH)
    await arrive()
    expect(core.reads()).toBe(2)
    expect(seen(prompts)).toEqual(typed('one!'))
    go()
    await saving
    await arrive()
    expect(core.reads()).toBeGreaterThan(2)
    expect(seen(prompts)).toEqual(clean('one!'))
  })
})

describe('another window', () => {
  const KEY = PROMPT_DRAFTS_KEY
  const OLD = hashOf('one\ntwo\n')

  it('types: it shows here too (V16)', async () => {
    const { core, prompts } = await start()
    elsewhere(KEY, { 'local/A1': { text: 'theirs', base: OLD } })
    expect(seen(prompts)).toEqual(typed('theirs'))
    elsewhere(KEY, { 'local/A1': { text: 'theirs!', base: OLD } })
    expect(seen(prompts)).toEqual(typed('theirs!'))
    expect(core.reads()).toBe(1)
  })

  it.each<[string, unknown, ReturnType<typeof typed>]>([
    ['saves', null, clean('theirs')],
    ['saves and types on', { 'local/A1': { text: 'more', base: hashOf('theirs') } }, typed('more')],
  ])('%s: read before anything changes here (V16)', async (_, drafts, after) => {
    const { core, prompts } = await start()
    elsewhere(KEY, { 'local/A1': { text: 'theirs', base: OLD } })
    const go = core.holdReads()
    // One on its way from before the save must not count.
    core.set('A1', 'one\ntwo\n')
    filesChanged(PATH)
    await arrive()
    core.set('A1', 'theirs')
    elsewhere(KEY, drafts)
    const all: unknown[] = []
    for (let i = 0; i < 40; i++) {
      await Promise.resolve()
      all.push(seen(prompts))
      if (i === 10) go()
    }
    await arrive()
    expect(seen(prompts)).toEqual(after)
    for (const shown of all) expect([typed('theirs'), after]).toContainEqual(shown)
  })
})

describe('what is kept for one that is gone', () => {
  it('goes with its agent once the list is read (V17)', async () => {
    savePromptDraft('local', 'A1', { text: 'mine', base: hashOf('one\ntwo\n') })
    savePromptDraft('local', 'A9', { text: 'x', base: null })
    savePromptDraft('m1', 'A9', { text: 'x', base: null })
    const core = fakePrompts([{ id: 'A1', content: 'one\ntwo\n' }])
    session.phase = 'ready'
    core.failReads(error(500, 'INTERNAL', 'No.'))
    const { prompts } = show()
    await arrive()
    expect(draft('A9')).toBeDefined()
    core.failReads(null)
    prompts.retry()
    await arrive()
    expect(draft('A9')).toBeUndefined()
    expect(draft('A1')).toBeDefined()
    expect(draft('A9', 'm1')).toBeDefined()
  })

  it('goes with its machine once the machines are read (V17)', async () => {
    savePromptDraft('m1', 'A1', { text: 'x', base: null })
    savePromptDraft('m2', 'A1', { text: 'x', base: null })
    savePromptDraft('local', 'A1', { text: 'x', base: null })
    await start()
    const kept = () => ['local', 'm1', 'm2'].filter((m) => draft('A1', m))
    expect(kept()).toEqual(['local', 'm1', 'm2'])
    machinesState.order = ['local', 'm2']
    machinesState.loaded = true
    await arrive()
    expect(kept()).toEqual(['local', 'm2'])
    // As on locking.
    machinesState.order = ['local']
    machinesState.loaded = false
    await arrive()
    expect(kept()).toEqual(['local', 'm2'])
  })
})

it('the files are read again once the connection is back', async () => {
  const { core, prompts } = await start()
  eventsState.reconnecting = true
  await arrive()
  core.set('A1', 'new')
  eventsState.reconnecting = false
  await arrive()
  expect(item(prompts).text).toBe('new')
})

const JUST = 'its file just changed. Check it and copy again.'
const AFTER = 'its file changed after the copy.'
/** A source with a BOM and both line endings, and what it is once `2` became `two!`. */
const MIXED = '\uFEFFone\r\ntwo\nthree\r\n'
const EDITED = '\uFEFFone\r\ntwo!\r\nthree\r\n'

describe('what another agent has against this one (V18)', () => {
  it('is told by the whole file a save would write', async () => {
    const { prompts } = await start(
      { id: 'A1', content: MIXED },
      { id: 'A2', content: MIXED },
      { id: 'A3', content: 'one\ntwo\nthree\n' },
      { id: 'A4', content: null },
      { id: 'A5', content: '' },
      { id: 'A6', content: '\uFEFF' },
      { id: 'A7', content: EDITED },
      { id: 'A8', state: 'unreadable', error: 'permission denied' },
      { id: 'A9', state: 'folder_missing' },
    )
    const all = () =>
      prompts.list.slice(1).map(({ id }) => prompts.relation('A1', id))
    const rest = ['unreadable', 'unreadable']
    expect(all()).toEqual(
      ['same', 'different', 'empty', 'empty', 'empty', 'different', ...rest],
    )
    prompts.edit('A1', 'one\ntwo!\nthree\n')
    expect(all()).toEqual(
      ['different', 'different', 'empty', 'empty', 'empty', 'same', ...rest],
    )
  })
})

describe('copying', () => {
  const agents: FakeAgent[] = [
    { id: 'A1', content: MIXED },
    { id: 'A2', content: 'theirs' },
    { id: 'A3', content: null },
  ]
  const done = (...ids: string[]) => ids.map((id) => ({ id, error: null }))

  it('writes the whole file, byte for byte (V19)', async () => {
    const { core, prompts } = await start(...agents)
    const copying = prompts.copy('A1', ['A2', 'A3'])
    expect(prompts.busy).toBe('copying')
    const outcome = await copying
    expect(prompts.busy).toBeNull()
    expect(outcome).toMatchObject({ source: null, targets: done('A2', 'A3') })
    expect(core.saves()).toEqual([
      { id: 'A2', base: hashOf('theirs'), content: MIXED },
      { id: 'A3', base: null, content: MIXED },
    ])
    expect(prompts.list.map((x) => x.text)).toEqual(Array(3).fill('one\ntwo\nthree\n'))
  })

  it('what is not saved is saved first (V19)', async () => {
    const { core, prompts } = await start(...agents)
    prompts.edit('A1', 'one\ntwo!\nthree\n')
    expect((await prompts.copy('A1', ['A2'])).source).toBeNull()
    expect(core.saves()).toEqual([
      { id: 'A1', base: hashOf(MIXED), content: EDITED },
      { id: 'A2', base: hashOf('theirs'), content: EDITED },
    ])
    expect(seen(prompts)).toEqual(clean('one\ntwo!\nthree\n'))
  })

  it('nothing is copied when that cannot be saved (V19)', async () => {
    const { core, prompts } = await start(...agents)
    prompts.edit('A1', 'mine')
    core.failSaves('A1', error(500, 'DISK_FULL', 'the disk is full'))
    const failed = (source: string) => ({ source, targets: [], record: null })
    expect(await prompts.copy('A1', ['A2'])).toEqual(failed('the disk is full'))

    core.failSaves('A1', null)
    core.set('A1', 'someone else')
    expect(await prompts.copy('A1', ['A2'])).toEqual(failed('the file has changed'))
    expect(item(prompts).changedOutside).toBe(true)
    // Known by now: not even asked.
    expect((await prompts.copy('A1', ['A2'])).source).toContain('changed somewhere else')
    expect(core.saves().map((save) => save.id)).toEqual(['A1', 'A1'])
    expect(core.contentOf('A2')).toBe('theirs')
  })

  it('each agent is told of on its own; a draft goes only where it was replaced (V20)', async () => {
    const { core, prompts } = await start(...agents, { id: 'A4', content: 'four' })
    for (const id of ['A2', 'A3', 'A4']) prompts.edit(id, `unsaved ${id}`)
    core.set('A2', 'changed just now')
    core.failSaves('A3', error(403, 'PATH_LOCKED', 'No.'))
    const { source, targets, record } = await prompts.copy('A1', ['A2', 'A3', 'A4'])
    expect(source).toBeNull()
    expect(targets).toEqual([{ id: 'A2', error: JUST }, { id: 'A3', error: 'No.' }, ...done('A4')])
    expect(record!.targets.map((target) => target.id)).toEqual(['A4'])
    expect(seen(prompts, 'A2')).toEqual({ text: 'unsaved A2', dirty: true, changedOutside: true })
    expect(seen(prompts, 'A3')).toEqual(typed('unsaved A3'))
    expect(seen(prompts, 'A4')).toEqual(clean('one\ntwo\nthree\n'))
    expect(core.contentOf('A2')).toBe('changed just now')
  })

  it('what is typed in one while it is written stays, to be saved', async () => {
    const { core, prompts } = await start(...agents)
    prompts.edit('A2', 'unsaved')
    const go = core.holdSaves()
    const copying = prompts.copy('A1', ['A2', 'A3'])
    prompts.edit('A3', 'typed')
    go()
    await copying
    expect(seen(prompts, 'A2')).toEqual(clean('one\ntwo\nthree\n'))
    expect(seen(prompts, 'A3')).toEqual(typed('typed'))
    expect(draft('A3')).toEqual({ text: 'typed', base: hashOf(MIXED) })
  })

  it('one failing to say it worked, and all failing (V20)', async () => {
    const { core, prompts } = await start(...agents)
    core.loseSaves('written')
    expect((await prompts.copy('A1', ['A2'])).targets).toEqual(done('A2'))
    core.loseSaves('unwritten')
    const { targets, record } = await prompts.copy('A1', ['A3'])
    expect(targets[0]!.error).toContain("Can't reach Alweice Hub.")
    expect(record).toBeNull()
  })
})

describe('taking a copy back', () => {
  async function copied(agents: FakeAgent[], before: (prompts: Prompts) => void = () => {}) {
    const all = await start({ id: 'A1', content: MIXED }, ...agents)
    before(all.prompts)
    const { record } = await all.prompts.copy('A1', agents.map((agent) => agent.id))
    calls.length = 0
    return { ...all, record: record! }
  }

  it('writes back what was there, or removes the file (V21)', async () => {
    const { core, prompts, record } = await copied([{ id: 'A2', content: '\uFEFFx\r\n' }, { id: 'A3', content: null }])
    const undoing = prompts.undoCopy(record)
    expect(prompts.busy).toBe('undoing')
    expect(await undoing).toEqual([])
    expect(core.saves()).toEqual([
      { id: 'A2', base: hashOf(MIXED), content: '\uFEFFx\r\n' },
      { id: 'A3', base: hashOf(MIXED), content: null },
    ])
    expect([core.contentOf('A2'), core.contentOf('A3')]).toEqual(['\uFEFFx\r\n', null])
    expect([seen(prompts, 'A2'), seen(prompts, 'A3')]).toEqual([clean('x\n'), clean('')])
  })

  it('what was not saved is there again, and still is not (V21)', async () => {
    const { core, prompts, record } = await copied([{ id: 'A2', content: 'theirs' }], (prompts) =>
      prompts.edit('A2', 'unsaved'),
    )
    expect(draft('A2')).toBeUndefined()
    expect(await prompts.undoCopy(record)).toEqual([])
    expect(core.contentOf('A2')).toBe('theirs')
    expect(seen(prompts, 'A2')).toEqual(typed('unsaved'))
    expect(draft('A2')).toEqual({ text: 'unsaved', base: hashOf('theirs') })
  })

  it('leaves alone what changed since, and says so (V21)', async () => {
    const { core, prompts, record } = await copied([{ id: 'A2' }, { id: 'A3' }, { id: 'A4' }])
    core.set('A2', 'changed since')
    core.failSaves('A4', error(403, 'PATH_LOCKED', 'No.'))
    expect(await prompts.undoCopy(record)).toEqual([
      { id: 'A2', error: AFTER },
      { id: 'A4', error: 'No.' },
    ])
    expect(core.contentOf('A2')).toBe('changed since')
    expect(core.contentOf('A3')).toBe('text of A3')
  })

  it('what failed for another reason than a change can be tried again, and only that', async () => {
    const { core, prompts, record } = await copied([{ id: 'A2' }, { id: 'A3' }, { id: 'A4' }])
    core.set('A2', 'changed since')
    core.failSaves('A4', error(403, 'PATH_LOCKED', 'No.'))
    const left = leftToUndo(record, await prompts.undoCopy(record))!
    expect(left.targets.map(({ id }) => id)).toEqual(['A4'])
    core.failSaves('A4', null)
    calls.length = 0
    const failed = await prompts.undoCopy(left)
    expect(failed).toEqual([])
    expect(core.saves()).toEqual([{ id: 'A4', base: hashOf(MIXED), content: 'text of A4' }])
    expect(leftToUndo(left, failed)).toBeNull()
    expect(leftToUndo(record, [{ id: 'A2', error: AFTER }])).toBeNull()
  })

  it.each(['theirs', null])(
    'tried again, one that was put back to %j without an answer has worked',
    async (content) => {
      const { core, prompts, record } = await copied([{ id: 'A2', content }], (prompts) =>
        prompts.edit('A2', 'unsaved'),
      )
      core.loseSaves('written')
      core.failReads(error(500, 'INTERNAL', 'No.'))
      const left = leftToUndo(record, await prompts.undoCopy(record))!
      expect(core.contentOf('A2')).toBe(content)
      expect(draft('A2')).toBeUndefined()

      core.loseSaves(null)
      core.failReads(null)
      expect(await prompts.undoCopy(left)).toEqual([])
      expect(core.contentOf('A2')).toBe(content)
      expect(seen(prompts, 'A2')).toEqual(typed('unsaved'))
    },
  )

  it('a file two agents share is written once; each gets its own draft back (V21)', async () => {
    const shared = { linkTo: '/h/shared', content: 'ours' }
    const { core, prompts, record } = await copied(
      [{ id: 'A2', ...shared }, { id: 'A3', ...shared }],
      (prompts) => {
        prompts.edit('A2', 'two')
        prompts.edit('A3', 'three')
      },
    )
    expect(record.targets).toHaveLength(2)
    expect(core.contentOf('A3')).toBe(MIXED)
    expect(await prompts.undoCopy(record)).toEqual([])
    expect(core.saves()).toEqual([{ id: 'A2', base: hashOf(MIXED), content: 'ours' }])
    expect([seen(prompts, 'A2'), seen(prompts, 'A3')]).toEqual([typed('two'), typed('three')])
  })

  it('keeps nothing once signed out meanwhile', async () => {
    const { core, prompts, record } = await copied([{ id: 'A2', content: 'theirs' }], (prompts) =>
      prompts.edit('A2', 'unsaved'),
    )
    const go = core.holdSaves()
    const undoing = prompts.undoCopy(record)
    clearPromptDrafts()
    go()
    await undoing
    expect(localStorage.getItem(PROMPT_DRAFTS_KEY)).toBeNull()
  })
})
