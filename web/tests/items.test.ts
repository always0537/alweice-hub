import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import type { Item, Request, ToolItem, ToolKind } from '../src/api'
import ConversationItem from '../src/components/conversation/ConversationItem.vue'
import QueuedItem from '../src/components/conversation/QueuedItem.vue'
import RequestCard from '../src/components/conversation/RequestCard.vue'
import ToolCard from '../src/components/conversation/ToolCard.vue'
import { sessionsState } from '../src/sessions'
import { answer, calls, error, sessionOf, useFakeCore } from './harness'

useFakeCore()

const mounted: VueWrapper[] = []
function track<T extends VueWrapper>(w: T): T {
  mounted.push(w)
  return w
}

function clipboard() {
  const writeText = vi.fn(() => Promise.resolve())
  Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
  return writeText
}

afterEach(() => {
  for (const w of mounted.splice(0)) w.unmount()
  Object.defineProperty(navigator, 'clipboard', { value: undefined, configurable: true })
})

const toolOf = (over: Partial<ToolItem> = {}): ToolItem => ({
  type: 'tool',
  title: 'Edit src/main.rs',
  ok: true,
  toolCallId: 't1',
  kind: 'edit',
  target: 'src/main.rs',
  input: null,
  output: null,
  diff: null,
  truncated: false,
  ...over,
})

const card = (tool: ToolItem, live = true) =>
  track(mount(ToolCard, { props: { tool, live }, attachTo: document.body }))

const item = (it: Item, live = true, streaming = false) =>
  track(mount(ConversationItem, { props: { item: it, live, streaming }, attachTo: document.body }))

const iconOf = (w: VueWrapper) => w.get('button svg').attributes('data-icon')

const row = (w: VueWrapper) => w.get('button')

describe('tool cards', () => {
  it('tool cards read kind and target', async () => {
    let w = card(toolOf())
    expect(iconOf(w)).toBe('pencil')
    expect(w.get('[data-test=tool-title]').text()).toBe('Edit src/main.rs')
    const target = w.get('[data-test=tool-target]')
    expect(target.text()).toBe('src/main.rs')
    expect(target.classes()).toContain('font-mono')
    expect(target.attributes('data-tip')).toBe('src/main.rs')

    const expected: [ToolKind, string, string][] = [
      ['read', 'file', 'Read'],
      ['edit', 'pencil', 'Edit'],
      ['write', 'pencil', 'Write'],
      ['delete', 'close', 'Delete'],
      ['move', 'files', 'Move'],
      ['search', 'search', 'Search'],
      ['execute', 'terminal', 'Run'],
      ['think', 'info', 'Think'],
      ['fetch', 'globe', 'Fetch'],
      ['switch_mode', 'bolt', 'Switch mode'],
      ['web_search', 'globe', 'Web search'],
      ['skill', 'bolt', 'Use skill'],
      ['agent', 'bolt', 'Delegate'],
      ['todos', 'list', 'Check to-dos'],
      ['other', 'bolt', 'Use tool'],
    ]
    for (const [kind, icon, verb] of expected) {
      w = card(toolOf({ kind, target: null }))
      expect(iconOf(w), kind).toBe(icon)
      expect(w.get('[data-test=tool-title]').text(), kind).toBe(verb)
      expect(w.find('[data-test=tool-target]').exists(), kind).toBe(false)
    }

    w = card(toolOf({ kind: null, target: null, title: 'Read <b>a</b>', output: 'x' }))
    expect(iconOf(w)).toBe('bolt')
    expect(w.get('[data-test=tool-title]').text()).toBe('Read <b>a</b>')
    expect(w.find('[data-test=tool-title] b').exists()).toBe(false)
    expect(row(w).attributes('aria-expanded')).toBeUndefined()
    await row(w).trigger('click')
    expect(w.find('[data-test=tool-body]').exists()).toBe(false)

    w = card({ type: 'tool', title: 'Search', ok: true } as ToolItem)
    expect(iconOf(w)).toBe('bolt')
    expect(w.get('[data-test=tool-title]').text()).toBe('Search')
    expect(row(w).attributes('aria-expanded')).toBeUndefined()
  })

  it('tool card states', async () => {
    const tool = () => w.get('[data-test=tool]')
    let w = card(toolOf({ ok: null }))
    expect(tool().attributes('data-state')).toBe('running')
    expect(w.get('.mark.mark-working').attributes('aria-label')).toBe('Running')
    expect(w.find('[data-test=tool-status]').exists()).toBe(false)

    await w.setProps({ tool: toolOf({ ok: true }) })
    expect(tool().attributes('data-state')).toBe('done')
    expect(w.find('.mark-working').exists()).toBe(false)
    expect(w.find('[data-test=tool-status]').exists()).toBe(false)
    expect(row(w).text()).not.toContain('Done')

    w = card(toolOf({ ok: false, output: 'no such file' }))
    expect(tool().attributes('data-state')).toBe('failed')
    expect(w.get('[data-test=tool-status]').text()).toBe('Failed')
    expect(row(w).attributes('aria-expanded')).toBe('true')
    expect(w.get('[data-test=tool-body] pre').text()).toBe('no such file')

    w = card(toolOf({ ok: null, kind: 'execute', target: 'ls' }))
    await w.setProps({ tool: toolOf({ ok: false, kind: 'execute', target: 'ls', output: 'boom' }) })
    expect(row(w).attributes('aria-expanded')).toBe('true')

    w = card(toolOf({ ok: null }), false)
    expect(tool().attributes('data-state')).toBe('done')
    expect(w.find('.mark-working').exists()).toBe(false)
    expect(w.find('[data-test=tool-status]').exists()).toBe(false)
  })

  it('tool card diffs', async () => {
    const writeText = clipboard()
    const diff = { path: 'src/main.rs', oldText: 'fn a() {}\n', newText: 'fn b() {}\n' }
    let w = card(toolOf({ diff }))
    const stat = w.get('[data-test=tool-diffstat]')
    expect(stat.findAll('span').map((s) => s.text())).toEqual(['+1', '−1'])
    expect(stat.attributes('aria-label')).toBe('1 lines added, 1 removed')
    expect(row(w).attributes('aria-expanded')).toBe('false')
    expect(w.find('[data-test=tool-body]').exists()).toBe(false)
    await row(w).trigger('click')
    const rows = w.findAll('[data-test=tool-body] [data-row]')
    expect(rows.map((r) => [r.attributes('data-row'), r.text()])).toEqual([
      ['del', '−fn a() {}'],
      ['add', '+fn b() {}'],
    ])
    expect(rows[0]!.classes()).toEqual(expect.arrayContaining(['bg-del', 'text-del-ink']))
    expect(rows[1]!.classes()).toEqual(expect.arrayContaining(['bg-add', 'text-add-ink']))
    const copy = w.get('[data-test=tool-body] button')
    expect(copy.attributes('aria-label')).toBe('Copy the edited code')
    await copy.trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith('fn b() {}\n')
    await row(w).trigger('click')
    expect(w.find('[data-test=tool-body]').exists()).toBe(false)

    w = card(toolOf({ kind: 'write', diff: { path: 'n.rs', oldText: null, newText: 'a\nb\n' } }))
    expect(w.get('[data-test=tool-diffstat]').text()).toBe('+2')
    expect(w.get('[data-test=tool-diffstat]').attributes('aria-label')).toBe(
      '2 lines added, 0 removed',
    )
    await row(w).trigger('click')
    expect(w.findAll('[data-row]').map((r) => r.attributes('data-row'))).toEqual(['add', 'add'])

    w = card(toolOf({ ok: false, diff, output: 'old_string not found' }))
    expect(w.find('[data-test=tool-diffstat]').exists()).toBe(false)
    expect(w.find('[data-row]').exists()).toBe(false)
    expect(w.get('[data-test=tool-body] pre').text()).toBe('old_string not found')
    expect(w.get('[data-test=tool-body] button').attributes('aria-label')).toBe('Copy tool output')
  })

  it('tool card output and input', async () => {
    const writeText = clipboard()
    let w = card(toolOf({ kind: 'execute', target: 'cargo test', output: 'test result: ok' }))
    expect(row(w).attributes('aria-expanded')).toBe('false')
    await row(w).trigger('click')
    const body = w.get('[data-test=tool-body]')
    expect(body.get('pre').text()).toBe('test result: ok')
    expect(body.find('[data-test=tool-truncated]').exists()).toBe(false)
    const copy = body.get('button')
    expect(copy.attributes('aria-label')).toBe('Copy tool output')
    await copy.trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith('test result: ok')

    w = card(toolOf({ kind: 'read', target: 'a.rs', output: 'fn main() {}' }))
    await row(w).trigger('click')
    expect(w.get('[data-test=tool-body] pre').text()).toBe('fn main() {}')

    const input = '{\n  "command": "ls"\n}'
    w = card(toolOf({ kind: 'execute', target: 'ls', input }))
    await row(w).trigger('click')
    expect(w.get('[data-test=tool-body] pre').element.textContent).toBe(input)

    w = card(toolOf({ kind: 'execute', target: 'ls' }))
    expect(row(w).attributes('aria-expanded')).toBeUndefined()
    await row(w).trigger('click')
    expect(w.find('[data-test=tool-body]').exists()).toBe(false)

    w = card(
      toolOf({
        kind: 'execute',
        target: 'x',
        output: '\x1b[32mok\x1b[0m <b>x</b>',
        truncated: true,
      }),
    )
    await row(w).trigger('click')
    const pre = w.get('[data-test=tool-body] pre')
    expect(pre.text()).toBe('ok <b>x</b>')
    expect(pre.find('b').exists()).toBe(false)
    expect(w.get('[data-test=tool-truncated]').text()).toBe('Output truncated')
  })
})

describe('items', () => {
  it('answers are markdown, prompts are not', async () => {
    const reply = { type: 'assistant', text: '**b**\n\n```js\nx\n```', messageId: 'm1' } as const
    let w = item(reply)
    const text = w.get('[data-test=item-text]')
    expect(text.find('strong').text()).toBe('b')
    expect(text.find('.code-block pre').text()).toBe('x')
    expect(text.find('.code-block button').text()).toBe('Copy code')
    expect(w.find('.is-streaming').exists()).toBe(false)

    w = item(reply, true, true)
    expect(w.find('.is-streaming').exists()).toBe(true)
    await w.setProps({ streaming: false })
    expect(w.find('.is-streaming').exists()).toBe(false)

    w = item({ type: 'user', text: '**b**' })
    expect(w.attributes('data-item')).toBe('user')
    expect(w.get('[data-test=item-text]').text()).toBe('**b**')
    expect(w.find('strong').exists()).toBe(false)
  })

  it('notices, answered requests and marks', () => {
    for (const text of ['Interrupted.', 'This turn failed: boom']) {
      const w = item({ type: 'notice', text })
      expect(w.attributes('data-item')).toBe('notice')
      const notice = w.get('[data-test=notice]')
      expect(notice.text()).toBe(text)
      expect(notice.classes()).toEqual(expect.arrayContaining(['text-center', 'text-[12.5px]']))
    }

    let w = item({ type: 'request', kind: 'permission', title: 'Run <b>ls</b>', label: 'Allow' })
    expect(w.get('[data-test=answered-request]').attributes('data-kind')).toBe('permission')
    expect(w.get('[data-test=request-title]').text()).toBe('Run <b>ls</b>')
    expect(w.get('[data-test=request-label]').text()).toBe('Allow')
    expect(w.find('[data-test=request-cancelled]').exists()).toBe(false)
    expect(w.find('b').exists()).toBe(false)
    w = item({ type: 'request', kind: 'plan', title: 'Plan', label: null })
    expect(w.get('[data-test=request-cancelled]').text()).toBe('Cancelled')
    expect(w.find('[data-test=request-label]').exists()).toBe(false)

    w = item({ type: 'user', text: 'lost', sent: false })
    expect(w.get('[data-test=not-sent]').text()).toBe('Not sent')
    w = item({ type: 'user', text: 'sent' })
    expect(w.find('[data-test=not-sent]').exists()).toBe(false)

    const queued = track(
      mount(QueuedItem, { props: { text: 'next **one**', spec: null, agentName: 'my agy' } }),
    )
    expect(queued.attributes('data-item')).toBe('queued')
    expect(queued.get('[data-test=item-text]').text()).toBe('next **one**')
    expect(queued.get('[data-test=queued]').text()).toBe('Queued')
    expect(queued.find('[data-test=deferred]').exists()).toBe(false)
  })

  it.each([
    ['question', '1. Which color?\n2. What size?', '1. Blue\n2. Extra large', 'request-label'],
    ['question', '1. Which color?\n2. What size?', null, 'request-cancelled'],
    ['permission', 'Run ls', 'Allow once', 'request-label'],
    ['question', 'Which color?', 'x'.repeat(2000), 'request-label'],
  ] as const)('an answered question is above its answer: %s %j', (kind, title, label, below) => {
    const box = item({ type: 'request', kind, title, label }).get('[data-test=answered-request]')
    expect(box.classes()).toEqual(expect.arrayContaining(['flex', 'flex-col', 'min-w-0']))
    const parts = [...box.element.children]
    expect(parts.map((part) => part.getAttribute('data-test'))).toEqual(['request-title', below])
    expect(parts.map((part) => part.textContent)).toEqual([title, label ?? 'Cancelled'])
    for (const part of parts) {
      const wraps = ['min-w-0', 'break-words', 'whitespace-pre-wrap']
      expect([...part.classList]).toEqual(expect.arrayContaining(wraps))
    }
  })

  it('a deferred message says when it is read, not Queued', () => {
    const w = track(
      mount(QueuedItem, {
        props: { text: 'later', spec: null, agentName: 'my agy', deferred: true },
      }),
    )
    expect(w.get('[data-test=item-text]').text()).toBe('later')
    expect(w.get('[data-test=deferred]').text()).toBe('my agy will read this with your next message')
    expect(w.text()).not.toContain('Queued')
  })
})

describe('what a lead decided', () => {
  const decided = (label: string, title: string) =>
    item({ type: 'request', kind: 'permission', title, label, by: 'lead' })

  it.each(['Lead allowed', 'Lead denied'])('%s is one line with what it was about', (label) => {
    const w = decided(label, 'git push <b>x</b>')
    expect(w.get('[data-test=lead-decision]').text()).toBe(`${label}: git push <b>x</b>`)
    expect(w.find('[data-test=answered-request]').exists()).toBe(false)
  })

  it('an answer is followed by the question', () => {
    const w = decided('Lead answered: Blue', 'Which colour?')
    expect(w.get('[data-test=lead-decision]').text()).toContain('Lead answered: Blue')
    expect(w.get('[data-test=lead-decision-about]').text()).toBe('Which colour?')
  })

  it('an answer of the user looks as it did', () => {
    const w = item({ type: 'request', kind: 'permission', title: 'ls', label: 'Allow', by: 'user' })
    expect(w.find('[data-test=lead-decision]').exists()).toBe(false)
    expect(w.get('[data-test=request-label]').text()).toBe('Allow')
  })
})

describe('the tools of a team', () => {
  const team = (target: string, input: object, over: Partial<ToolItem> = {}) =>
    card(toolOf({ kind: 'team', title: target, target, input: JSON.stringify(input), ...over }))
  const title = (w: VueWrapper) => w.get('[data-test=tool-title]').text()

  beforeEach(() => {
    sessionsState.sessions = [sessionOf('S2', { title: 'Fix tests' })]
  })

  it.each([
    ['list_agents', {}, 'List agents'],
    ['stop_worker', { worker: 'S2' }, 'Stop worker Fix tests'],
    ['end_worker', { worker: 'S9' }, 'End worker S9'],
    ['answer_worker', { worker: 'S2', request: 'g1-q1' }, 'Answer worker Fix tests'],
    ['ask_user', { worker: 'S2', request: 'g1-q1', note: 'Is that OK?' }, 'Ask you for Fix tests'],
    ['create_worker', { task: 'Run them', title: 'Tests' }, 'Open worker Tests'],
    ['create_worker', { task: 'Run them' }, 'Open worker'],
    ['train_worker', { worker: 'S2' }, 'Use team tool Fix tests'],
  ])('%s %j says what it does, and to which worker', (tool, input, words) => {
    const w = team(tool, input)
    expect(iconOf(w)).toBe('layers')
    expect(title(w)).toBe(words)
  })

  it('a worker that was opened is named as in the list', () => {
    const opened = (id: string) => ({ output: `{"session":"${id}"}\nIt has started.` })
    expect(title(team('create_worker', { title: 'Tests' }, opened('S2')))).toBe(
      'Open worker Fix tests',
    )
    expect(title(team('create_worker', {}, opened('S9')))).toBe('Open worker S9')
  })

  it('shows that it runs, and why it failed', () => {
    const running = team('stop_worker', { worker: 'S2' }, { ok: null })
    expect(running.get('[data-test=tool]').attributes('data-state')).toBe('running')
    const why = 'That worker is not in your team.'
    const failed = team('stop_worker', { worker: 'S2' }, { ok: false, output: why })
    expect(failed.get('[data-test=tool-status]').text()).toBe('Failed')
    expect(failed.get('[data-test=tool-body] pre').text()).toBe(why)
  })

  it('with an input it cannot read shows the tool alone', () => {
    const w = card(toolOf({ kind: 'team', target: 'stop_worker', input: '{"worker":' }))
    expect(title(w)).toBe('Stop worker')
  })
})

describe('request cards', () => {
  const requestOf = (over: Partial<Request> = {}): Request => ({
    requestId: 'r1',
    kind: 'permission',
    title: 'Run <b>ls</b>',
    body: null,
    options: [
      { id: 'allow', label: 'Allow once' },
      { id: 'deny', label: 'Deny' },
    ],
    ...over,
  })
  const requestCard = (request: Request) =>
    track(mount(RequestCard, { props: { sessionId: 'S1', request }, attachTo: document.body }))
  const posts = (id: string) => calls.filter((c) => c.path === `/api/sessions/S1/requests/${id}`)

  it('request cards look like V1', async () => {
    answer('POST /api/sessions/S1/requests/r1', error(409, 'ALREADY_ANSWERED', 'Already.'))
    let w = requestCard(requestOf())
    const root = w.get('[data-test=request]')
    expect(root.classes()).toEqual(expect.arrayContaining(['border-waiting-border', 'bg-waiting-tint']))
    expect(w.get('[data-test=request-title]').text()).toBe('Run <b>ls</b>')
    expect(w.find('b').exists()).toBe(false)
    const options = w.findAll('[data-test=request-option]')
    expect(options.map((o) => o.text())).toEqual(['Allow once', 'Deny'])
    expect(options[0]!.classes()).toContain('bg-waiting-btn')
    expect(options[1]!.classes()).toContain('bg-surface')
    expect(options[1]!.classes()).not.toContain('bg-waiting-btn')
    await options[0]!.trigger('click')
    await flushPromises()
    expect(posts('r1')).toHaveLength(1)
    expect(JSON.parse(posts('r1')[0]!.body!)).toEqual({ optionId: 'allow' })
    expect(w.find('[data-test=request-error]').exists()).toBe(false)

    answer('POST /api/sessions/S1/requests/r2', error(400, 'BAD_ANSWER', 'Not an option.'))
    w = requestCard(
      requestOf({
        requestId: 'r2',
        kind: 'plan',
        title: 'Plan',
        body: '**x** and <b>y</b>',
        options: [{ id: 'go', label: 'Go' }],
      }),
    )
    const body = w.get('[data-test=request-body]')
    expect(body.find('strong').text()).toBe('x')
    expect(body.find('b').exists()).toBe(false)
    expect(body.text()).toContain('<b>y</b>')
    expect(body.classes()).toEqual(expect.arrayContaining(['max-h-[260px]', 'overflow-y-auto']))
    await w.get('[data-test=request-option]').trigger('click')
    await flushPromises()
    expect(w.get('[data-test=request-error]').text()).toBe('Not an option.')
  })

  it('questions need every answer', async () => {
    answer('POST /api/sessions/S1/requests/q1', { status: 204 })
    const w = requestCard(
      requestOf({
        requestId: 'q1',
        kind: 'question',
        title: 'Questions',
        options: [],
        questions: [
          {
            id: '0',
            text: 'Which one?',
            multi: false,
            options: [
              { id: '0', label: 'A' },
              { id: '1', label: 'B' },
            ],
          },
          {
            id: '1',
            text: 'Which ones?',
            multi: true,
            options: [
              { id: '0', label: 'X' },
              { id: '1', label: 'Y' },
              { id: '2', label: 'Z' },
            ],
          },
        ],
      }),
    )
    const questions = w.findAll('[data-test=question]')
    expect(questions.map((q) => q.get('[data-test=question-text]').text())).toEqual([
      'Which one?',
      'Which ones?',
    ])
    const first = questions[0]!.findAll('[data-test=question-option]')
    const second = questions[1]!.findAll('[data-test=question-option]')
    expect(first.map((o) => o.attributes('type'))).toEqual(['radio', 'radio'])
    expect(second.map((o) => o.attributes('type'))).toEqual(['checkbox', 'checkbox', 'checkbox'])
    const submit = () => w.get('[data-test=submit-answer]')
    expect(submit().text()).toBe('Send answers')
    expect(submit().attributes('type')).toBe('submit')
    expect(submit().classes()).toContain('bg-waiting-btn')
    expect(submit().attributes('disabled')).toBeDefined()

    await first[0]!.setValue(true)
    await first[1]!.setValue(true)
    expect(submit().attributes('disabled')).toBeDefined()
    await second[2]!.setValue(true)
    await second[1]!.setValue(true)
    await second[1]!.setValue(false)
    await second[0]!.setValue(true)
    expect(submit().attributes('disabled')).toBeUndefined()
    await w.get('form').trigger('submit')
    await flushPromises()
    expect(posts('q1')).toHaveLength(1)
    expect(JSON.parse(posts('q1')[0]!.body!)).toEqual({ answers: { '0': ['1'], '1': ['0', '2'] } })
  })
})
