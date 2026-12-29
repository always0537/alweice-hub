// System prompt of Settings (PRD-65), in the whole app. How it reads, saves and copies without the
// page is in prompts.test.ts; where it scrolls to on a real screen is in e2e/system-prompt.spec.ts.
import { undo } from '@codemirror/commands'
import { EditorView } from '@codemirror/view'
import { describe, expect, it, vi } from 'vitest'
import type { MachineView } from '../src/api'
import { lockNow, markUnlocked } from '../src/lock'
import { topOf } from '../src/files/edit/editor'
import { PROMPT_DRAFTS_KEY, savePromptDraft } from '../src/promptDrafts'
import { offsetIn, placeAt, scrollTopOf } from '../src/promptPlace'
import { closeDialog, openSettings, ui } from '../src/ui'
import { filesChanged } from './file-tab-helpers'
import { answer, calls, error, KINDS, lastSocket, open, settle, state, useFakeCore, wrapper } from './harness'
import { arrive, elsewhere, type FakeAgent, fakePrompts, hashOf } from './prompts-helpers'

useFakeCore()

const ok = (body: unknown) => ({ status: 200, body })
const machine = (id: string, over: Partial<MachineView> = {}): MachineView => ({
  id,
  name: `box-${id}`,
  target: `wc@${id}`,
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.17.0',
  remoteApi: 1,
  features: ['files', 'plugins'],
  ...over,
})

async function hello(machines: MachineView[]) {
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines: Object.fromEntries(machines.map((m) => [m.id, `R-${m.id}`])) },
  })
  await settle()
}

const AGENTS: FakeAgent[] = [
  { id: 'A1', name: 'work', content: '# Rules\n\nBe brief.\n' },
  { id: 'A2', name: 'home', content: 'home rules' },
  { id: 'A3', name: 'codex', content: null },
]

/** Signed in with `machines`, and the page shown. */
async function start(agents: FakeAgent[] = AGENTS, machines: MachineView[] = []) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/machines', ok({ machines, configHosts: [] }))
  for (const { id } of machines) {
    const at = `/api/machines/${id}/api`
    answer(`GET ${at}/sessions`, ok({ sessions: [], seq: 0, run: `R-${id}` }))
    answer(`GET ${at}/quotas`, ok({ seq: 0, quotas: [] }))
    answer(`GET ${at}/agents`, ok({ agents: [] }))
    answer(`GET ${at}/agent-kinds`, ok(KINDS))
    answer(`GET ${at}/agents/scan`, ok({ clis: [], candidates: [] }))
  }
  const core = fakePrompts(agents)
  await open('/')
  await hello(machines)
  await show()
  return core
}
async function show() {
  openSettings('systemPrompt')
  await arrive()
}
const byTest = (test: string) => wrapper.find(`[data-test=${test}]`)
const has = (test: string) => byTest(test).exists()
const isOff = (test: string) => byTest(test).attributes('disabled') !== undefined
const press = async (test: string) => {
  await wrapper.get(`[data-test=${test}]`).trigger('click')
  await arrive()
}
const tabs = () => wrapper.findAll('[data-test=prompt-tab]')
const goTo = async (name: string) => {
  await tabs()
    .find((tab) => tab.text().startsWith(name))!
    .trigger('click')
  await arrive()
}
const selected = () => wrapper.get('[data-test=prompt-tab][aria-selected=true]').text()
/** The names of the agents with something not saved. */
const unsaved = () =>
  tabs()
    .filter((tab) => tab.find('[data-test=prompt-dirty]').exists())
    .map((tab) => tab.get('.truncate').text())
const status = () => byTest('prompt-status').text()
const pressed = () =>
  ['read', 'edit'].filter((v) => byTest(`prompt-view-${v}`).attributes('aria-pressed') === 'true')
const editor = () => {
  const root = (byTest('prompt-editor').element as HTMLElement).shadowRoot!
  return EditorView.findFromDOM(root.querySelector<HTMLElement>('.cm-content')!)!
}
const text = () => editor().state.doc.toString()
async function type(insert: string, at = 0) {
  editor().dispatch({ changes: { from: at, insert }, userEvent: 'input.type' })
  await arrive()
}
async function edit(name: string, insert: string) {
  await goTo(name)
  await press('prompt-view-edit')
  await type(insert)
}
async function key(init: KeyboardEventInit) {
  const e = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init })
  document.activeElement!.dispatchEvent(e)
  await arrive()
  return e.defaultPrevented
}
const PATH = '/h/A1/CLAUDE.md'

describe('the agents', () => {
  it('have a tab each, the first one shown, with the path under them (V22)', async () => {
    await start()
    expect(tabs().map((tab) => tab.text())).toEqual(['work', 'home', 'codex'])
    expect(selected()).toBe('work')
    expect(byTest('prompt-path').text()).toBe(PATH)
    const inOrder = tabs()[0]!.element.compareDocumentPosition(byTest('prompt-path').element)
    expect(inOrder & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    await goTo('home')
    expect(byTest('prompt-path').text()).toBe('/h/A2/CLAUDE.md')
    expect(byTest('prompt-reader').text()).toBe('home rules')
  })

  it('are gone through with the arrows, Home and End (V22)', async () => {
    await start()
    const tab = wrapper.get<HTMLElement>('[data-test=prompt-tab]')
    tab.element.focus()
    for (const [pressedKey, name] of [
      ['ArrowRight', 'home'],
      ['End', 'codex'],
      ['ArrowRight', 'work'],
      ['ArrowLeft', 'codex'],
      ['Home', 'work'],
    ]) {
      expect(await key({ key: pressedKey })).toBe(true)
      expect(selected()).toBe(name)
      expect(document.activeElement!.textContent).toContain(name)
    }
    expect(await key({ key: 'ArrowRight', altKey: true })).toBe(false)
    expect(selected()).toBe('work')
  })
})

describe('how a prompt is first seen (V23)', () => {
  it('to read when it says something', async () => {
    await start()
    expect(pressed()).toEqual(['read'])
    expect(byTest('prompt-reader').get('h1').text()).toBe('Rules')
    expect(byTest('prompt-reader').attributes('tabindex')).toBe('0')
    expect(has('prompt-editor')).toBe(false)
  })

  it.each([null, ''])('to edit when there is none, or nothing in it (%j)', async (content) => {
    await start([{ id: 'A1', name: 'work', content }])
    expect(pressed()).toEqual(['edit'])
    const shown = editor().contentDOM.querySelector('.cm-placeholder')!.textContent
    expect(shown).toBe('work has no system prompt yet. Write one here.')
    expect(editor().contentDOM.getAttribute('aria-label')).toBe('System prompt of work')
    await press('prompt-view-read')
    expect(byTest('prompt-reader').text()).toBe('work has no system prompt yet.')
  })

  it('and then as chosen, for each agent', async () => {
    await start()
    await press('prompt-view-edit')
    expect(document.activeElement).toBe(byTest('prompt-editor').element)
    await goTo('home')
    expect(pressed()).toEqual(['read'])
    await goTo('work')
    expect(pressed()).toEqual(['edit'])
  })

  it('HTML in it is only text', async () => {
    await start([{ id: 'A1', content: '<img src=x onerror=alert(1)>' }])
    expect(byTest('prompt-reader').find('img').exists()).toBe(false)
    expect(byTest('prompt-reader').text()).toContain('<img')
  })
})

describe('typing and saving (V24)', () => {
  it('Save writes it, once', async () => {
    const core = await start()
    expect([isOff('prompt-save'), has('prompt-undo'), status()]).toEqual([true, false, ''])
    await edit('work', 'New ')
    expect(unsaved()).toEqual(['work'])
    expect(status()).toBe('Not saved yet')
    await press('prompt-view-read')
    expect(byTest('prompt-reader').text()).toContain('New # Rules')

    const go = core.holdSaves()
    await press('prompt-save')
    expect(status()).toBe('Saving…')
    expect([isOff('prompt-save'), isOff('prompt-undo')]).toEqual([true, true])
    await key({ key: 's', ctrlKey: true })
    go()
    await arrive()
    expect(core.saves()).toHaveLength(1)
    expect(core.contentOf('A1')).toBe('New # Rules\n\nBe brief.\n')
    expect(status()).toBe('Saved. New conversations use it. In an open one, type /reload.')
    expect(unsaved()).toEqual([])
    expect(isOff('prompt-save')).toBe(true)

    await press('prompt-view-edit')
    await type('x')
    expect(status()).toBe('Not saved yet')
  })

  it.each([{ ctrlKey: true }, { metaKey: true }])('%o and S does too', async (modifier) => {
    const core = await start()
    expect(await key({ key: 's', ...modifier })).toBe(true)
    expect(core.saves()).toEqual([])
    await edit('work', 'x')
    expect(await key({ key: 's', ...modifier })).toBe(true)
    expect(core.contentOf('A1')).toBe('x# Rules\n\nBe brief.\n')
    expect(await key({ key: 's' })).toBe(false)
  })

  it('Undo takes it back, and the keyboard can bring it again', async () => {
    const core = await start()
    await edit('work', 'New ')
    await press('prompt-undo')
    expect(text()).toBe('# Rules\n\nBe brief.\n')
    expect([status(), unsaved(), has('prompt-undo')]).toEqual(['', [], false])
    undo(editor())
    await arrive()
    expect(text()).toBe('New # Rules\n\nBe brief.\n')
    expect(unsaved()).toEqual(['work'])
    expect(core.saves()).toEqual([])
  })

  it('a save that fails says why, until something is typed', async () => {
    const core = await start()
    await edit('work', 'x')
    core.failSaves('A1', error(500, 'DISK_FULL', 'the disk is full'))
    await press('prompt-save')
    expect(status()).toBe("Couldn't save: the disk is full")
    expect(unsaved()).toEqual(['work'])
    await type('y')
    expect(status()).toBe('Not saved yet')
  })

  it('what a save came to is not said of another agent', async () => {
    const core = await start()
    await edit('work', 'x')
    const go = core.holdSaves()
    await press('prompt-save')
    await goTo('home')
    go()
    await arrive()
    expect(status()).toBe('')
    await goTo('work')
    expect(status()).toBe('')
  })

  it('undoing never brings back the text of another agent', async () => {
    await start()
    await edit('work', 'x')
    await edit('home', 'y')
    undo(editor())
    await arrive()
    expect(text()).toBe('home rules')
    expect(undo(editor())).toBe(false)
    await goTo('work')
    undo(editor())
    await arrive()
    expect(text()).toBe('# Rules\n\nBe brief.\n')
  })
})

describe('what is not saved is there again (V25)', () => {
  const typed = 'x# Rules\n\nBe brief.\n'
  it.each<[string, () => Promise<void>]>([
    [
      'another agent',
      async () => {
        await goTo('home')
        await goTo('work')
      },
    ],
    [
      'another part',
      async () => {
        await press('settings-nav-agents')
        expect(has('system-prompt')).toBe(false)
        await press('settings-nav-systemPrompt')
      },
    ],
    [
      'another machine',
      async () => {
        ui.machine = 'a'
        await arrive()
        expect(tabs().map((tab) => tab.text())).toEqual(['there'])
        expect(unsaved()).toEqual([])
        ui.machine = 'local'
        await arrive()
      },
    ],
    [
      'Settings closed',
      async () => {
        closeDialog()
        await arrive()
        await show()
      },
    ],
    [
      'locked',
      async () => {
        lockNow()
        await arrive()
        expect(has('system-prompt')).toBe(false)
        markUnlocked()
        await arrive()
        await hello([machine('a')])
        await arrive()
      },
    ],
    [
      'the page loaded again',
      async () => {
        wrapper.unmount()
        await open('/')
        await hello([machine('a')])
        await show()
      },
    ],
  ])('after %s', async (_, leave) => {
    await start(AGENTS, [machine('a')])
    fakePrompts([{ id: 'B1', name: 'there' }], 'a')
    await edit('work', 'x')
    await leave()
    expect(unsaved()).toEqual(['work'])
    await goTo('work')
    if (pressed()[0] === 'read') await press('prompt-view-edit')
    expect(text()).toBe(typed)
    expect(status()).toBe('Not saved yet')
  })
})

describe('what there is to say about a file (V26)', () => {
  it('changed somewhere else: which one to keep', async () => {
    const core = await start()
    const change = async (content: string) => {
      core.set('A1', content)
      filesChanged(PATH)
      await arrive()
    }
    await edit('work', 'mine ')
    await change('theirs')
    expect(byTest('prompt-changed').text()).toContain(
      'This file was changed somewhere else while you were editing.',
    )
    expect([isOff('prompt-save'), has('prompt-undo'), status()]).toEqual([true, false, ''])
    await key({ key: 's', ctrlKey: true })
    expect(core.saves()).toEqual([])
    await press('prompt-load-theirs')
    expect([text(), has('prompt-changed'), unsaved()]).toEqual(['theirs', false, []])

    await type('mine ')
    await change('theirs again')
    await press('prompt-keep-mine')
    expect(core.contentOf('A1')).toBe('mine theirs')
    expect(has('prompt-changed')).toBe(false)
    expect(status()).toBe('Saved. New conversations use it. In an open one, type /reload.')
  })

  it('changed as it is saved: only that is said, not that saving failed', async () => {
    const core = await start()
    await edit('work', 'mine ')
    core.set('A1', 'theirs')
    await press('prompt-save')
    expect(has('prompt-changed')).toBe(true)
    expect(status()).toBe('')
  })

  it.each<[string, Partial<FakeAgent>, string]>([
    ['unreadable', { state: 'unreadable', error: 'permission denied' }, "Couldn't read this file: permission denied"],
    ['without its folder', { state: 'folder_missing' }, "This agent's folder is missing: /h/A1"],
  ])('%s: why, and nothing to do; the others go on', async (_, over, why) => {
    savePromptDraft('local', 'A1', { text: 'mine', base: 'h' })
    await start([{ ...AGENTS[0]!, ...over }, AGENTS[1]!])
    expect(byTest('prompt-unreadable').text()).toBe(why)
    for (const test of ['view-read', 'view-edit', 'save', 'undo', 'reader', 'editor', 'changed']) {
      expect(has(`prompt-${test}`), test).toBe(false)
    }
    expect(await key({ key: 's', ctrlKey: true })).toBe(true)
    await edit('home', 'x')
    await press('prompt-save')
    expect(status()).toBe('Saved. New conversations use it. In an open one, type /reload.')
    expect(unsaved()).toEqual(['work'])
  })

  it('longer than the agent reads: told as it is typed, and saved all the same', async () => {
    const core = await start([{ id: 'A1', name: 'g', content: '\uFEFF中\r\n', maxBytes: 9 }])
    await press('prompt-view-edit')
    expect(has('prompt-notice')).toBe(false)
    await type('12')
    expect(byTest('prompt-notice').text()).toBe(
      'g reads only the first 9 bytes. The rest is ignored.',
    )
    await press('prompt-save')
    expect(core.contentOf('A1')).toBe('\uFEFF12中\r\n')
  })

  it('a large limit is written with commas', async () => {
    await start([{ id: 'A1', name: 'g', content: 'x'.repeat(24001), maxBytes: 24000 }])
    expect(byTest('prompt-notice').text()).toContain('first 24,000 bytes')
  })

  it('another file read instead, a link, and who shares it', async () => {
    await start([
      { id: 'A1', name: 'one', instead: '/h/A1/AGENTS.override.md', overrides: true, linkTo: '/real' },
      { id: 'A2', name: 'two', linkTo: '/real' },
      { id: 'A3', name: 'three', linkTo: '/real', instead: '/h/A3/x', overrides: false },
    ])
    expect(byTest('prompt-notice').text()).toBe(
      'one reads AGENTS.override.md instead of this file.Also used by two, three: they change together.',
    )
    expect(byTest('prompt-path').text()).toContain('Link to /real')
    await goTo('three')
    expect(byTest('prompt-notice').text()).toBe('Also used by one, two: they change together.')
  })
})

describe('when there is nothing to show (V27)', () => {
  it('no agents: where to add one', async () => {
    await start([], [machine('a')])
    fakePrompts([], 'a')
    ui.machine = 'a'
    await arrive()
    expect(byTest('no-prompts').text()).toBe('No agents on this machine yet.')
    await press('prompts-open-agents')
    expect([ui.section, ui.machine]).toEqual(['agents', 'a'])
  })

  it('the list cannot be read: tried again', async () => {
    const core = await start([])
    core.failReads(error(500, 'INTERNAL', 'No.'))
    closeDialog()
    await arrive()
    await show()
    expect(byTest('prompts-error').text()).toBe("Couldn't read the system prompts: No.")
    core.failReads(null)
    await press('prompts-retry')
    expect(has('no-prompts')).toBe(true)
  })

  it('a machine that is offline says so; another one is read and written there', async () => {
    const local = await start(AGENTS, [machine('a'), machine('b', { state: 'offline', reason: 'unreachable' })])
    const there = fakePrompts([{ id: 'B1', name: 'there', content: null }], 'a')
    ui.machine = 'b'
    await arrive()
    expect(byTest('system-prompt-notice').text()).toBe('box-b is offline. Reconnect it in Machines.')
    expect(has('prompt-manager')).toBe(false)
    const picker = byTest('system-prompt-machine').element
    calls.length = 0
    ui.machine = 'a'
    await arrive()
    expect(byTest('system-prompt-machine').element).toBe(picker)
    await type('x')
    await press('prompt-save')
    expect(there.contentOf('B1')).toBe('x')
    expect(local.saves()).toEqual([])
    const asked = calls.map((c) => c.path).filter((path) => path.includes('prompt'))
    expect(asked.length).toBeGreaterThan(1)
    for (const path of asked) expect(path).toMatch(/^\/api\/machines\/a\/api\//)
  })
})

describe('a new content that comes by itself (V35)', () => {
  const lines = (n: number, word = 'line') =>
    Array.from({ length: n }, (_, i) => `${word} ${i + 1}\n`).join('')

  /** Scrolls down by `y`; what is at the top then, by the heights CodeMirror guesses. */
  function scrollTo(view: EditorView, y: number) {
    topOf(view)
    view.scrollDOM.scrollTop = y
    return topOf(view)
  }

  it('the same line stays at the top, the focus where it was, and what was typed can come back', async () => {
    const core = await start([{ id: 'A1', name: 'work', content: lines(300) }])
    await press('prompt-view-edit')
    await type('typed ')
    await press('prompt-save')
    const saved = text()
    const view = editor()
    view.focus()
    const top = scrollTo(view, 1405)
    expect(top.line).toBeGreaterThan(50)
    const scroll = vi.spyOn(EditorView, 'scrollIntoView')
    core.set('A1', `new first\n${saved}`)
    filesChanged(PATH)
    await arrive()
    expect(text()).toBe(`new first\n${saved}`)
    expect(scroll.mock.calls.at(-1)).toEqual([
      view.state.doc.line(top.line + 1).from,
      expect.objectContaining({ y: 'start' }),
    ])
    expect(document.activeElement).toBe(byTest('prompt-editor').element)
    expect(unsaved()).toEqual([])

    undo(view)
    expect(text()).toBe(saved)
    undo(view)
    expect(text()).toBe(lines(300))
    scroll.mockRestore()
  })

  it('shorter than that line: its end', async () => {
    const core = await start([{ id: 'A1', name: 'work', content: lines(300) }])
    await press('prompt-view-edit')
    const view = editor()
    scrollTo(view, 1405)
    const scroll = vi.spyOn(EditorView, 'scrollIntoView')
    core.set('A1', 'short')
    filesChanged(PATH)
    await arrive()
    expect(scroll.mock.calls.at(-1)).toEqual([5, expect.objectContaining({ y: 'end' })])
    expect(hashOf(text())).toBe(hashOf('short'))
    scroll.mockRestore()
  })
})

describe('a place in the text', () => {
  // A heading, a paragraph of one long line, and a code block of four, with empty lines between.
  const lines = ['# T', '', 'long', '', '```', 'a', 'b', '```', '']
  const boxes = [
    { line: 1, top: 12, bottom: 40 },
    { line: 3, top: 50, bottom: 250 },
    { line: 5, top: 262, bottom: 362 },
  ]
  it.each([
    [0, null],
    [60, { line: 2, offset: 10 }],
    // Far into the paragraph it is still that, and not the empty line after it.
    [240, { line: 2, offset: 190 }],
    [262 + 60, { line: 6, offset: 10 }],
    [361, { line: 7, offset: 24 }],
    // Between two blocks: a little above the next one.
    [255, { line: 4, offset: -7 }],
  ])('scrolled to %i is %j, and back', (top, place) => {
    expect(placeAt(boxes, top, lines)).toEqual(place)
    expect(scrollTopOf(boxes, place, lines)).toBe(top)
  })

  it('an item with a list in it has only its own lines', () => {
    const items = ['- one', '  more', '  - two']
    const nested = [
      { line: 1, top: 0, bottom: 90 },
      { line: 1, top: 0, bottom: 90 },
      { line: 3, top: 60, bottom: 90 },
    ]
    expect(placeAt(nested, 40, items)).toEqual({ line: 1, offset: 10 })
    expect(placeAt(nested, 70, items)).toEqual({ line: 2, offset: 10 })
    expect(scrollTopOf(nested, { line: 1, offset: 10 }, items)).toBe(40)
  })

  it('a line lower here than it was scrolled past still shows its end', () => {
    expect(scrollTopOf(boxes, { line: 2, offset: 900 }, lines)).toBe(50 + 200 - 24)
    expect(offsetIn(30, 20)).toBe(0)
    // The empty line after a block: the end of the block.
    expect(scrollTopOf(boxes, { line: 3, offset: 0 }, lines)).toBe(50 + 200 - 24)
    expect(scrollTopOf(boxes, { line: 9, offset: 0 }, lines)).toBe('end')
  })
})

describe('copying to other agents', () => {
  const items = () => wrapper.findAll('[data-test=prompt-copy-target]')
  const rowOf = (name: string) => items().find((row) => row.get('.truncate').text() === name)!
  const boxOf = (name: string) => rowOf(name).get<HTMLInputElement>('input')
  const rows = () =>
    items().map((row) => {
      const { checked, disabled } = row.get<HTMLInputElement>('input').element
      const said = row.findAll('.truncate, .ml-auto > span, p').map((el) => el.text())
      return [said.join(' '), disabled ? 'off' : checked]
    })
  const go = () => byTest('prompt-copy-go')
  const all = () => byTest('prompt-copy-all')
  const list = () => byTest('prompt-copy-list')
  async function choose(...names: string[]) {
    for (const name of names) await boxOf(name).setValue(true)
    await arrive()
  }
  const MORE: FakeAgent[] = [
    { id: 'A1', name: 'work', content: 'rules' },
    { id: 'A2', name: 'home', content: 'home rules' },
    { id: 'A3', name: 'codex', content: null },
    { id: 'A4', name: 'twin', content: 'rules' },
  ]

  describe('the list (V28)', () => {
    it('says what each has, and none is chosen', async () => {
      await start([
        ...MORE,
        { id: 'A5', name: 'locked', state: 'unreadable', error: 'permission denied' },
        { id: 'A6', name: 'lost', state: 'folder_missing' },
      ])
      await press('prompt-copy-to')
      expect(list().text()).toContain("Copy work's prompt to")
      expect(rows()).toEqual([
        ['home Different', false],
        ['codex Empty', false],
        ['twin Same', 'off'],
        ["locked Couldn't read this file: permission denied", 'off'],
        ["lost This agent's folder is missing: /h/A6", 'off'],
      ])
      expect([go().text(), isOff('prompt-copy-go')]).toEqual(['Copy', true])
      expect(list().text()).not.toContain('Replaces')
      expect(document.activeElement).toBe(boxOf('home').element)
      await press('prompt-copy-cancel')
      expect(list().exists()).toBe(false)
      expect(document.activeElement).toBe(byTest('prompt-copy-to').element)
    })

    it('All is all that can be chosen; what is lost is said of those chosen', async () => {
      await start(MORE)
      await edit('twin', 'typed ')
      await goTo('work')
      await press('prompt-copy-to')
      expect(rows()).toEqual([
        ['home Different', false],
        ['codex Empty', false],
        ['twin Not saved Same', false],
      ])
      await choose('codex')
      expect(go().text()).toBe('Copy to 1 agent')
      expect(list().text()).not.toContain('replace')
      await all().setValue(true)
      expect(rows().map(([, on]) => on)).toEqual([true, true, true])
      expect(go().text()).toBe('Copy to 3 agents')
      expect(list().text()).toContain('Replaces the whole prompt of home.')
      expect(list().text()).toContain('Unsaved text of twin will be replaced too.')
      await all().setValue(false)
      expect(isOff('prompt-copy-go')).toBe(true)
    })

    it('there is no All for one, and Cancel has the focus when there is none', async () => {
      await start([MORE[0]!, MORE[3]!])
      await press('prompt-copy-to')
      expect(rows()).toEqual([['twin Same', 'off']])
      expect(all().exists()).toBe(false)
      expect(document.activeElement).toBe(byTest('prompt-copy-cancel').element)
    })

    it('there is no button with one agent, and none to press with nothing to copy', async () => {
      await start([MORE[0]!])
      expect(has('prompt-copy-to')).toBe(false)
      closeDialog()
      await arrive()
      fakePrompts(MORE)
      await show()
      expect(isOff('prompt-copy-to')).toBe(false)
      await goTo('codex')
      expect(isOff('prompt-copy-to')).toBe(true)
      await type('x')
      expect(isOff('prompt-copy-to')).toBe(false)
    })

    it('says what an agent does not read', async () => {
      await start([
        MORE[0]!,
        { id: 'B1', name: 'short', content: null, maxBytes: 4 },
        { id: 'B2', name: 'other', content: 'x', instead: '/h/B2/AGENTS.override.md', overrides: true },
        { id: 'B3', name: 'fits', content: 'x', maxBytes: 5 },
      ])
      await press('prompt-copy-to')
      expect(rowOf('short').text()).toContain('short reads only the first 4 bytes.')
      expect(rowOf('other').text()).toContain('other reads AGENTS.override.md instead of this file.')
      expect(rowOf('fits').text()).not.toContain('reads')
    })

    it('says who else gets it, where a file is shared', async () => {
      await start([
        MORE[0]!,
        { id: 'B1', name: 'one', linkTo: '/real' },
        { id: 'B2', name: 'two', linkTo: '/real' },
      ])
      await press('prompt-copy-to')
      expect(rowOf('one').text()).toContain('Also used by two: they change together.')
      expect(rowOf('two').text()).toContain('Also used by one: they change together.')
    })

    it('follows the files; what can no longer be chosen no longer is', async () => {
      const core = await start(MORE)
      await press('prompt-copy-to')
      await choose('home', 'codex')
      core.set('A2', 'rules')
      filesChanged('/h/A2/CLAUDE.md')
      await arrive()
      expect(rows()[0]).toEqual(['home Same', 'off'])
      expect(go().text()).toBe('Copy to 1 agent')
      core.set('A2', 'other')
      filesChanged('/h/A2/CLAUDE.md')
      await arrive()
      expect(rows()[0]).toEqual(['home Different', false])
    })

    it.each<[string, () => Promise<unknown>]>([
      ['the other view', () => press('prompt-view-read')],
      ['another agent', () => goTo('home')],
      ['typing', () => type('x')],
      ['making it bigger', () => press('prompt-bigger')],
      ['its own button', () => press('prompt-copy-to')],
    ])('is closed by %s', async (_, act) => {
      await start(MORE)
      await press('prompt-view-edit')
      await press('prompt-copy-to')
      expect(list().exists()).toBe(true)
      await act()
      expect(list().exists()).toBe(false)
    })
  })

  describe('the copy (V29)', () => {
    async function copy(...names: string[]) {
      await press('prompt-copy-to')
      await choose(...names)
      await press('prompt-copy-go')
    }

    it('is made, said, and taken back', async () => {
      const core = await start(MORE)
      await goTo('codex')
      expect(pressed()).toEqual(['edit'])
      await goTo('work')
      const open = core.holdSaves()
      await copy('home', 'codex')
      expect(list().exists()).toBe(false)
      expect(status()).toBe('Copying…')
      expect(isOff('prompt-copy-to')).toBe(true)
      open()
      await arrive()
      expect(status()).toBe('Copied to home, codex. New conversations use it. In an open one, type /reload.')
      expect(document.activeElement).toBe(byTest('prompt-copy-to').element)
      expect([core.contentOf('A2'), core.contentOf('A3')]).toEqual(['rules', 'rules'])

      await press('prompt-undo')
      expect(status()).toBe('Copy undone')
      expect(has('prompt-undo')).toBe(false)
      expect([core.contentOf('A2'), core.contentOf('A3')]).toEqual(['home rules', null])
    })

    it('an agent it was made to is seen as if for the first time', async () => {
      await start(MORE)
      await goTo('codex')
      await goTo('work')
      await copy('codex')
      await goTo('codex')
      expect(pressed()).toEqual(['read'])
      expect(byTest('prompt-reader').text()).toBe('rules')
    })

    it('saves first what is not saved', async () => {
      const core = await start(MORE)
      await edit('work', 'x')
      await press('prompt-copy-to')
      expect(go().text()).toBe('Save and copy')
      await choose('home', 'codex')
      expect(go().text()).toBe('Save and copy to 2 agents')
      await press('prompt-copy-go')
      expect(core.saves().map(({ id, content }) => [id, content])).toEqual([
        ['A1', 'xrules'],
        ['A2', 'xrules'],
        ['A3', 'xrules'],
      ])
      expect(unsaved()).toEqual([])
      expect(status()).toBe('Copied to home, codex. New conversations use it. In an open one, type /reload.')
    })

    it('what cannot be saved is not copied', async () => {
      const core = await start(MORE)
      await edit('work', 'x')
      core.failSaves('A1', error(500, 'DISK_FULL', 'the disk is full'))
      await copy('home')
      expect(status()).toBe("Couldn't save: the disk is full")
      expect(core.contentOf('A2')).toBe('home rules')
    })

    it('says of each that did not get it why, and which was not changed back', async () => {
      const core = await start(MORE)
      core.failSaves('A3', error(403, 'PATH_LOCKED', 'No'))
      await goTo('twin')
      await edit('twin', 'typed ')
      await goTo('work')
      await press('prompt-copy-to')
      await choose('home', 'codex', 'twin')
      core.set('A4', 'just now')
      await press('prompt-copy-go')
      expect(status()).toBe(
        'Copied to home. Not copied to codex: No. Not copied to twin: its file just changed. Check it and copy again.',
      )
      core.set('A2', 'since then')
      await press('prompt-undo')
      expect(status()).toBe('home was not changed back: its file changed after the copy.')
      expect(core.contentOf('A2')).toBe('since then')
    })

    it('one of two not changed back; none copied', async () => {
      const core = await start(MORE)
      await copy('home', 'codex')
      core.set('A2', 'since then')
      await press('prompt-undo')
      expect(status()).toBe(
        'Copy undone. home was not changed back: its file changed after the copy.',
      )
      core.failSaves('A3', error(403, 'PATH_LOCKED', 'No.'))
      await copy('codex')
      expect(status()).toBe('Not copied to codex: No.')
      expect(has('prompt-undo')).toBe(false)
    })

    it('Undo stays for those it could not reach, and is then only about them', async () => {
      const core = await start(MORE)
      await copy('home', 'codex')
      core.failSaves('A3', error(403, 'PATH_LOCKED', 'No.'))
      await press('prompt-undo')
      expect(status()).toBe('Copy undone. codex was not changed back: No.')
      expect(core.contentOf('A2')).toBe('home rules')
      core.failSaves('A3', null)
      calls.length = 0
      await press('prompt-undo')
      expect(core.saves().map(({ id }) => id)).toEqual(['A3'])
      expect([status(), has('prompt-undo')]).toEqual(['Copy undone', false])
      expect(core.contentOf('A3')).toBeNull()
    })

    it.each<[string, () => Promise<unknown>]>([
      ['another agent', () => goTo('home').then(() => goTo('work'))],
      ['typing', () => type('x').then(() => press('prompt-undo'))],
    ])('nor can one that failed after %s', async (_, act) => {
      const core = await start(MORE)
      await press('prompt-view-edit')
      await copy('home')
      core.failSaves('A2', error(403, 'PATH_LOCKED', 'No.'))
      await press('prompt-undo')
      expect(has('prompt-undo')).toBe(true)
      await act()
      expect(has('prompt-undo')).toBe(false)
    })

    it('nor once another window typed in it: Undo is about that then', async () => {
      const core = await start(MORE)
      await copy('home')
      elsewhere(PROMPT_DRAFTS_KEY, { 'local/A1': { text: 'theirs', base: hashOf('rules') } })
      await arrive()
      expect(status()).toBe('Not saved yet')
      await press('prompt-undo')
      expect(has('prompt-undo')).toBe(false)
      expect(core.contentOf('A2')).toBe('rules')
    })

    it.each<[string, () => Promise<unknown>]>([
      ['another agent', () => goTo('home').then(() => goTo('work'))],
      ['typing and taking that back', () => type('x').then(() => press('prompt-undo'))],
      [
        'another part',
        () => press('settings-nav-agents').then(() => press('settings-nav-systemPrompt')),
      ],
    ])('cannot be taken back any more after %s', async (_, act) => {
      await start(MORE)
      await press('prompt-view-edit')
      await copy('home')
      expect(has('prompt-undo')).toBe(true)
      await act()
      expect(has('prompt-undo')).toBe(false)
      expect(status()).toBe('')
    })
  })
})

describe('enlarged (V30)', () => {
  const isShown = (selector: string) => wrapper.find(selector).isVisible()
  const heading = () => byTest('settings-heading').text()
  const PARTS = ['nav[aria-label=Settings]', '[data-test=system-prompt-machine]', '[role=dialog] [role=tablist]']
  const label = () => byTest('prompt-bigger').attributes('aria-label')

  it('only the prompt is left, the same editor in it; and back', async () => {
    await start(AGENTS, [machine('a')])
    await edit('work', 'x')
    const { element } = byTest('prompt-editor')
    const view = editor()
    for (const isBig of [true, false]) {
      await press('prompt-bigger')
      expect(PARTS.map(isShown)).toEqual(PARTS.map(() => !isBig))
      expect(wrapper.find('dialog > header').exists()).toBe(!isBig)
      expect([heading(), label()]).toEqual(
        isBig ? ['work', 'Make smaller'] : ['System prompt', 'Make bigger'],
      )
      expect(wrapper.get('dialog').attributes('aria-label')).toBe(isBig ? 'Settings' : undefined)
      expect(byTest('prompt-editor').element).toBe(element)
      expect(editor()).toBe(view)
      expect(text()).toBe('x# Rules\n\nBe brief.\n')
      for (const test of ['prompt-path', 'prompt-save']) expect(has(test)).toBe(true)
    }
    undo(editor())
    await arrive()
    expect(unsaved()).toEqual([])
  })

  it('Escape closes the list, then makes it smaller, then closes Settings', async () => {
    await start()
    await press('prompt-bigger')
    await press('prompt-copy-to')
    expect(await key({ key: 'Escape' })).toBe(true)
    expect([has('prompt-copy-list'), heading()]).toEqual([false, 'work'])
    expect(await key({ key: 'Escape' })).toBe(true)
    expect(heading()).toBe('System prompt')
    expect(await key({ key: 'Escape' })).toBe(false)
  })

  it.each<[string, () => void]>([
    ['another part is shown', () => (ui.section = 'agents')],
    ['the machine cannot be used', () => (ui.machine = 'b')],
  ])('is over when %s', async (_, leave) => {
    await start(AGENTS, [machine('b', { state: 'offline', reason: 'unreachable' })])
    await press('prompt-bigger')
    leave()
    await arrive()
    expect(isShown(PARTS[0]!)).toBe(true)
    ui.machine = 'local'
    ui.section = 'systemPrompt'
    await arrive()
    expect(heading()).toBe('System prompt')
  })
})
