// The files a turn changed, drawn as a card at the end of the turn (PRD-11), and the diff view it
// shares with the tool card.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { mount, type VueWrapper } from '@vue/test-utils'
import type { Item, Session, ToolDiff } from '../src/api'
import ChangedFiles from '../src/components/conversation/ChangedFiles.vue'
import DiffView from '../src/components/conversation/DiffView.vue'
import type { ChangedFile } from '../src/components/conversation/turns'
import { sessionsState } from '../src/sessions'
import { answer, lastSocket, open, sessionOf, settle, state, useFakeCore, wrapper } from './harness'

useFakeCore()

beforeEach(() => {
  sessionsState.sessions = null
  sessionsState.hasAgents = null
})

const mounted: VueWrapper[] = []
function track<T extends VueWrapper>(w: T): T {
  mounted.push(w)
  return w
}

afterEach(() => {
  for (const w of mounted.splice(0)) w.unmount()
})

const diffView = (diff: ToolDiff) => track(mount(DiffView, { props: { diff } }))

/** Each row's kind and text. */
const rowsOf = (w: { findAll: VueWrapper['findAll'] }) =>
  w.findAll('[data-row]').map((r) => [r.attributes('data-row'), r.text()])

describe('the diff view', () => {
  it('diff view draws rows', () => {
    let w = diffView({ path: 'a', oldText: 'old\n', newText: 'new\n' })
    expect(rowsOf(w)).toEqual([
      ['del', '−old'],
      ['add', '+new'],
    ])
    const rows = w.findAll('[data-row]')
    expect(rows[0]!.classes()).toEqual(expect.arrayContaining(['bg-del', 'text-del-ink']))
    expect(rows[1]!.classes()).toEqual(expect.arrayContaining(['bg-add', 'text-add-ink']))
    // Kept lines have a blank sign.
    w = diffView({ path: 'a', oldText: 'x\nold\n', newText: 'x\nnew\n' })
    expect(w.findAll('[data-row]').map((r) => r.attributes('data-row'))).toEqual(['ctx', 'del', 'add'])
    // A new file: all added.
    w = diffView({ path: 'n', oldText: null, newText: 'a\nb\n' })
    expect(rowsOf(w)).toEqual([
      ['add', '+a'],
      ['add', '+b'],
    ])
    // Terminal color codes are taken out; nothing is read as HTML.
    w = diffView({ path: 'h', oldText: null, newText: '\x1b[31m<b>red</b>\x1b[0m\n' })
    expect(rowsOf(w)).toEqual([['add', '+<b>red</b>']])
    expect(w.find('b').exists()).toBe(false)
  })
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

/** Signed in with S1 open (ended unless `session` says otherwise), the events connected. */
async function openS1(items: Item[], session: Partial<Session> = { state: 'ended' }, over = {}) {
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
      turnRunning: false,
      seq: 5,
      model: null,
      mode: null,
      models: [],
      modes: [],
      ...over,
    },
  })
  await open('/sessions/S1')
  lastSocket().serverOpen()
  lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
  await settle()
}

const u = (text = 'do it'): Item => ({ type: 'user', text })
const a = (text = 'done'): Item => ({ type: 'assistant', text })
const run = (over: Record<string, unknown> = {}): Item =>
  ({
    type: 'tool',
    title: 'Run ls',
    ok: true,
    kind: 'execute',
    target: 'ls',
    input: null,
    output: 'fine',
    diff: null,
    truncated: false,
    ...over,
  }) as Item
const edit = (path: string, diff: ToolDiff | null, over: Record<string, unknown> = {}): Item =>
  run({ title: `Edit ${path}`, kind: 'edit', target: path, output: null, diff, ...over })

const oneLine = (path: string): ToolDiff => ({ path, oldText: 'old\n', newText: 'new\n' })

const byTest = (name: string) => wrapper.find(`[data-test=${name}]`)

const card = (files: ChangedFile[], items: Item[] = []) =>
  track(mount(ChangedFiles, { props: { files, items }, attachTo: document.body }))

const file = (path: string, added: number | null, removed: number | null, diffs: number[] = []) => ({
  path,
  added,
  removed,
  diffs,
})

/** The title's text with its whitespace made single spaces. */
const titleOf = (w: VueWrapper) =>
  w.get('[data-test=changed-files-title]').element.textContent!.replace(/\s+/g, ' ').trim()

describe('the changed files card', () => {
  it('changed files show only for a finished turn that changed files', async () => {
    expect(card([]).find('[data-test=changed-files]').exists()).toBe(false)
    expect(card([file('a.rs', 1, 1, [0])], [edit('a.rs', oneLine('a.rs'))]).find('[data-test=changed-files]').exists()).toBe(true)

    // A finished turn with a successful edit.
    await openS1([u(), edit('a.rs', oneLine('a.rs')), a()])
    expect(byTest('changed-files').exists()).toBe(true)
    wrapper.unmount()

    // Only commands, a failed edit, an edit without a result: no card.
    await openS1([
      u(),
      run(),
      edit('c.rs', oneLine('c.rs'), { ok: false, output: 'old_string not found' }),
      edit('d.rs', oneLine('d.rs'), { ok: null }),
      a(),
    ])
    expect(byTest('turn').exists()).toBe(true)
    expect(byTest('changed-files').exists()).toBe(false)
    wrapper.unmount()

    // The running turn: no card, even with a successful edit.
    await openS1([u(), edit('a.rs', oneLine('a.rs'))], { state: 'running' }, { turnRunning: true })
    expect(byTest('turn').exists()).toBe(true)
    expect(byTest('changed-files').exists()).toBe(false)
  })

  it('title counts files and lines', () => {
    let w = card([file('a', 40, 7), file('b', 2, 0), file('c', null, null)])
    expect(titleOf(w)).toBe('3 files +42 −7')
    const stat = w.get('[data-test=changed-files-title] [role=img]')
    expect(stat.attributes('aria-label')).toBe('42 lines added, 7 removed')
    expect(stat.find('.text-add-ink').text()).toBe('+42')
    expect(stat.find('.text-del-ink').text()).toBe('−7')

    w = card([file('a', 1, 0)])
    expect(titleOf(w)).toBe('1 file +1')
    expect(w.find('[data-test=changed-files-title] .text-del-ink').exists()).toBe(false)

    w = card([file('a', 0, 3), file('b', 0, 2)])
    expect(titleOf(w)).toBe('2 files −5')
    expect(w.find('[data-test=changed-files-title] .text-add-ink').exists()).toBe(false)

    w = card([file('a', null, null), file('b', null, null)])
    expect(titleOf(w)).toBe('2 files')
    expect(w.find('[data-test=changed-files-title] [role=img]').exists()).toBe(false)
  })

  it('one row per file', () => {
    const long = 'src/components/conversation/a/very/long/path/to/some/file.ts'
    const w = card([file(long, 3, 1, [0]), file('gone.rs', null, null), file('b.rs', 0, 2, [1])], [
      edit(long, { path: long, oldText: 'a\n', newText: 'b\nc\nd\n' }),
      edit('b.rs', { path: 'b.rs', oldText: 'x\ny\n', newText: '' }),
    ])
    const rows = w.findAll('[data-test=changed-file]')
    expect(rows.map((r) => r.get('[data-test=changed-file-path]').text())).toEqual([
      long,
      'gone.rs',
      'b.rs',
    ])
    expect(rows[0]!.get('[data-test=changed-file-path]').attributes('data-tip')).toBe(long)
    const stat = rows[0]!.get('[data-test=changed-file-stat]')
    expect(stat.findAll('span').map((s) => s.text())).toEqual(['+3', '−1'])
    expect(stat.attributes('aria-label')).toBe('3 lines added, 1 removed')
    expect(stat.attributes('role')).toBe('img')
    expect(rows[2]!.get('[data-test=changed-file-stat]').text()).toBe('−2')
    // No diff: only the path, and it does not open.
    expect(rows[1]!.find('[data-test=changed-file-stat]').exists()).toBe(false)
    expect(rows[1]!.find('button').exists()).toBe(false)
    expect(rows[1]!.find('[aria-expanded]').exists()).toBe(false)
    expect(rows[0]!.get('button').attributes('aria-expanded')).toBe('false')
  })

  it('a row opens to its diffs in order', async () => {
    const first = { path: 'a.rs', oldText: 'one\n', newText: 'two\n' }
    const second = { path: 'a.rs', oldText: null, newText: 'three\n' }
    const items = [u(), edit('a.rs', first), run(), edit('a.rs', second), a()]
    const w = card([file('a.rs', 2, 1, [1, 3]), file('b.rs', 1, 1, [2])], [
      ...items.slice(0, 2),
      edit('b.rs', oneLine('b.rs')),
      ...items.slice(3),
    ])
    const row = w.findAll('[data-test=changed-file]')[0]!
    const btn = row.get('button')
    expect(row.find('[data-test=changed-file-body]').exists()).toBe(false)
    await btn.trigger('click')
    expect(btn.attributes('aria-expanded')).toBe('true')
    const body = row.get('[data-test=changed-file-body]')
    expect(body.findAll('pre')).toHaveLength(2)
    expect(rowsOf(body)).toEqual([
      ['del', '−one'],
      ['add', '+two'],
      ['add', '+three'],
    ])
    // The other row stays closed.
    expect(w.findAll('[data-test=changed-file-body]')).toHaveLength(1)
    await btn.trigger('click')
    expect(btn.attributes('aria-expanded')).toBe('false')
    expect(row.find('[data-test=changed-file-body]').exists()).toBe(false)
  })

  it('the card is the last thing of a turn', async () => {
    await openS1([u(), edit('a.rs', oneLine('a.rs')), run(), a('All done.')])
    const turn = byTest('turn')
    const last = () => turn.get('ol').element.lastElementChild as HTMLElement
    // Folded: the user's message, the summary row, the answer, then the card.
    expect(turn.attributes('data-folded')).toBe('true')
    expect(last().dataset.test).toBe('changed-files')
    const prev = last().previousElementSibling as HTMLElement
    expect(prev.dataset.item).toBe('assistant')
    expect(prev.textContent).toContain('All done.')
    // Open, and folded again.
    await byTest('turn-summary').trigger('click')
    expect(turn.attributes('data-folded')).toBe('false')
    expect(last().dataset.test).toBe('changed-files')
    await byTest('turn-summary').trigger('click')
    expect(turn.attributes('data-folded')).toBe('true')
    expect(last().dataset.test).toBe('changed-files')
    expect(turn.findAll('[data-test=changed-files]')).toHaveLength(1)
  })
})
