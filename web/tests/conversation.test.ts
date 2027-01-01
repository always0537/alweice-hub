import { describe, expect, it } from 'vitest'
import type { CompactionTrigger, Item, ItemsView, QueuedPrompt, ToolTodos } from '../src/api'
import { applyEvent, compactionBusy } from '../src/conversation'
import { texts } from '../src/texts'
import type { SessionEvent } from '../src/events'
import { sessionOf } from './harness'

const viewOf = (): ItemsView => ({
  items: [],
  unavailable: false,
  session: sessionOf('S1', { state: 'running' }),
  pending: [],
  queued: [],
  turnRunning: true,
  seq: 0,
  model: null,
  mode: null,
  models: null,
  modes: null,
})

let seq = 0
const ev = (type: string, data: Record<string, unknown>): SessionEvent =>
  ({ seq: ++seq, type: `session.${type}`, session: 'S1', data }) as SessionEvent

const nulls = { output: null, diff: null, title: null, kind: null, target: null, truncated: false }

describe('conversation', () => {
  it('a closed request keeps who answered it', () => {
    const view = viewOf()
    const request = { requestId: 'r1', kind: 'permission', title: 'git push', body: null, options: [] }
    const closed = { requestId: 'r1', outcome: 'answered', label: 'Lead allowed' }
    applyEvent(view, ev('request', request))
    applyEvent(view, ev('request_closed', { ...closed, by: 'lead' }))
    const item = { type: 'request', kind: 'permission', title: 'git push', label: 'Lead allowed' }
    expect(view.items).toEqual([{ ...item, by: 'lead' }])
  })

  it.each([
    ['answered', 'question', '1. Blue\n2. L', '1. Which color?\n2. What size?'],
    ['cancelled', 'question', null, '1. Which color?\n2. What size?'],
    ['answered', 'permission', 'Allow once', 'Pick'],
  ])('a closed question keeps what was asked: %s %s', (outcome, kind, label, title) => {
    const view = viewOf()
    const texts = kind === 'question' ? ['Which color?', 'What size?'] : []
    const questions = texts.map((text, i) => ({ id: `${i}`, text, options: [], multi: false }))
    const request = { requestId: 'r1', kind, title: 'Pick', body: null, options: [], questions }
    applyEvent(view, ev('request', request))
    applyEvent(view, ev('request_closed', { requestId: 'r1', outcome, label }))
    expect(view.items).toEqual([{ type: 'request', kind, title, label }])
  })

  it('tool events fold like the core', () => {
    const view = viewOf()
    const diff = { path: 'src/main.rs', oldText: 'fn a() {}\n', newText: 'fn b() {}\n' }
    applyEvent(
      view,
      ev('tool_call', {
        toolCallId: 't1',
        title: 'Edit src/main.rs',
        kind: 'edit',
        target: 'src/main.rs',
        input: null,
        diff,
        truncated: false,
      }),
    )
    expect(view.items).toEqual([
      {
        type: 'tool',
        title: 'Edit src/main.rs',
        ok: null,
        toolCallId: 't1',
        kind: 'edit',
        target: 'src/main.rs',
        input: null,
        output: null,
        diff,
        todos: null,
        truncated: false,
      },
    ])

    applyEvent(view, ev('tool_result', { toolCallId: 't1', ok: true, ...nulls }))
    expect(view.items[0]).toMatchObject({
      ok: true,
      title: 'Edit src/main.rs',
      kind: 'edit',
      target: 'src/main.rs',
      diff,
      output: null,
      truncated: false,
    })

    const diff2 = { path: 'b.rs', oldText: null, newText: 'x\n' }
    applyEvent(
      view,
      ev('tool_call', {
        toolCallId: 't2',
        title: 'Run',
        kind: 'execute',
        target: 'ls',
        input: '{}',
        diff: null,
        truncated: true,
      }),
    )
    applyEvent(
      view,
      ev('tool_result', {
        toolCallId: 't2',
        ok: false,
        output: 'boom',
        diff: diff2,
        title: 'Write b.rs',
        kind: 'write',
        target: 'b.rs',
        truncated: false,
      }),
    )
    expect(view.items[1]).toEqual({
      type: 'tool',
      title: 'Write b.rs',
      ok: false,
      toolCallId: 't2',
      kind: 'write',
      target: 'b.rs',
      input: '{}',
      output: 'boom',
      diff: diff2,
      todos: null,
      truncated: true,
    })
    applyEvent(view, ev('tool_call', { toolCallId: 't3', title: 'Read', kind: 'read' }))
    applyEvent(view, ev('tool_result', { toolCallId: 't3', ok: true, truncated: true }))
    expect(view.items[2]).toMatchObject({ truncated: true })

    applyEvent(view, ev('tool_call', { toolCallId: 't4', title: 'Old' }))
    expect(view.items[3]).toEqual({
      type: 'tool',
      title: 'Old',
      ok: null,
      toolCallId: 't4',
      kind: null,
      target: null,
      input: null,
      output: null,
      diff: null,
      todos: null,
      truncated: false,
    })
    applyEvent(view, ev('tool_result', { toolCallId: 't4', ok: true }))
    expect(view.items[3]).toMatchObject({ ok: true, title: 'Old', kind: null, output: null })
    expect(view.items[3]).toMatchObject({ truncated: false })
  })

  it('tool todos follow the call and the result', () => {
    const view = viewOf()
    const replace: ToolTodos = {
      op: 'replace',
      items: [{ id: null, text: '寫測試', status: 'in_progress' }],
    }
    const add: ToolTodos = { op: 'add', items: [{ id: '3', text: '回答', status: 'pending' }] }
    const call = (id: string, todos?: ToolTodos) =>
      ev('tool_call', { toolCallId: id, title: 'Task', kind: 'todos', ...(todos && { todos }) })

    applyEvent(view, call('t1', replace))
    expect(view.items[0]).toMatchObject({ todos: replace })
    applyEvent(view, ev('tool_result', { toolCallId: 't1', ok: true, ...nulls, todos: null }))
    expect(view.items[0]).toMatchObject({ ok: true, todos: replace })
    applyEvent(view, ev('tool_result', { toolCallId: 't1', ok: true }))
    expect(view.items[0]).toMatchObject({ todos: replace })

    applyEvent(view, call('t2'))
    expect(view.items[1]).toMatchObject({ todos: null })
    applyEvent(view, ev('tool_result', { toolCallId: 't2', ok: true, todos: add }))
    expect(view.items[1]).toMatchObject({ todos: add })

    applyEvent(view, call('t3', replace))
    applyEvent(view, ev('tool_result', { toolCallId: 't3', ok: true, todos: add }))
    expect(view.items[2]).toMatchObject({ todos: add })
  })

  it('thinking folds like the core', () => {
    const view = viewOf()
    const think = (messageId: string, delta: string) => ev('thinking', { messageId, delta })
    applyEvent(view, think('m3', 'A'))
    applyEvent(view, think('m3', 'B'))
    applyEvent(view, think('m4', 'C'))
    applyEvent(view, think('m4', 'D'))
    expect(view.items).toEqual([{ type: 'thinking', text: 'AB\n\nCD', messageId: 'm4' }])

    applyEvent(view, ev('text', { messageId: 'm4', delta: 'E' }))
    applyEvent(view, think('m4', 'F'))
    applyEvent(view, ev('text', { messageId: 'm4', delta: 'G' }))
    expect(view.items).toEqual([
      { type: 'thinking', text: 'AB\n\nCD', messageId: 'm4' },
      { type: 'assistant', text: 'E', messageId: 'm4' },
      { type: 'thinking', text: 'F', messageId: 'm4' },
      { type: 'assistant', text: 'G', messageId: 'm4' },
    ])
  })

  it('merges a picture card', () => {
    const view = viewOf()
    const id = '3b9e'.padEnd(32, '0')
    const call = (toolCallId: string, extra: Record<string, unknown> = {}) =>
      ev('tool_call', {
        toolCallId,
        title: 'Flow',
        kind: 'picture',
        target: 'Flow',
        ...extra,
      })
    applyEvent(view, call('p1', { picture: { path: 'C:\\d\\flow.html', title: 'Flow' } }))
    expect(view.items[0]).toMatchObject({
      kind: 'picture',
      picture: { id: null, path: 'C:\\d\\flow.html', title: 'Flow' },
    })
    applyEvent(
      view,
      ev('tool_result', {
        toolCallId: 'p1',
        ok: true,
        title: null,
        kind: 'picture',
        target: null,
        output: `Shown in the conversation as picture ${id}.`,
        picture: { id },
      }),
    )
    expect(view.items[0]).toMatchObject({
      ok: true,
      title: 'Flow',
      target: 'Flow',
      picture: { id, path: 'C:\\d\\flow.html', title: 'Flow' },
    })

    applyEvent(view, call('p2', { picture: { path: 'C:\\d\\x.html' } }))
    applyEvent(
      view,
      ev('tool_result', { toolCallId: 'p2', ok: false, output: 'File not found: x.html' }),
    )
    expect(view.items[1]).toMatchObject({
      ok: false,
      output: 'File not found: x.html',
      picture: { id: null, path: 'C:\\d\\x.html', title: null },
    })

    applyEvent(view, ev('tool_call', { toolCallId: 't1', title: 'Read', kind: 'read' }))
    applyEvent(view, ev('tool_result', { toolCallId: 't1', ok: true, picture: { id } }))
    expect(view.items[2]).not.toHaveProperty('picture')
  })
})

describe('messages with pictures (PRD-51)', () => {
  const pictures = [`${'a'.repeat(64)}.png`]

  it('keep them when queued, read and dropped', () => {
    const view = viewOf()
    for (const queueId of ['p2', 'p3', 'p4']) {
      applyEvent(view, ev('prompt_queued', { queueId, text: '', pictures }))
    }
    expect(view.queued[0]).toEqual({ queueId: 'p2', text: '', pictures })
    applyEvent(view, ev('user_message', { queueId: 'p2', text: '', pictures }))
    applyEvent(view, ev('user_message', { queueId: 'p3', text: '', midTurn: true, pictures }))
    applyEvent(view, ev('prompt_dropped', { queueId: 'p4' }))
    expect(view.queued).toEqual([])
    expect(view.items).toEqual([
      { type: 'user', text: '', pictures },
      { type: 'user', text: '', midTurn: true, pictures },
      { type: 'user', text: '', sent: false, pictures },
    ])
  })
})

describe('messages sent while the agent works (PRD-49)', () => {
  it('a message read mid-turn says so', () => {
    const view = viewOf()
    view.queued = [
      { queueId: 'p2', text: 'plan B' },
      { queueId: 'p3', text: 'next' },
    ]
    applyEvent(view, ev('user_message', { queueId: 'p2', text: 'plan B', midTurn: true }))
    expect(view.queued).toEqual([{ queueId: 'p3', text: 'next' }])
    expect(view.items).toEqual([{ type: 'user', text: 'plan B', midTurn: true }])
    applyEvent(view, ev('user_message', { queueId: 'p3', text: 'next' }))
    expect(view.queued).toEqual([])
    expect(view.items[1]).toEqual({ type: 'user', text: 'next' })
    expect('midTurn' in view.items[1]!).toBe(false)
  })

  it('a deferred message stays queued until it is read', () => {
    const view = viewOf()
    applyEvent(view, ev('prompt_queued', { queueId: 'p2', text: 'later' }))
    applyEvent(view, ev('prompt_deferred', { queueId: 'p2' }))
    expect(view.queued).toEqual([{ queueId: 'p2', text: 'later', deferred: true }])
    expect(view.items).toEqual([])
    applyEvent(view, ev('user_message', { queueId: 'p2', text: 'later' }))
    expect(view.queued).toEqual([])
    expect(view.items).toEqual([{ type: 'user', text: 'later' }])
  })

  it('only a deferred message stays when the session ends', () => {
    const view = viewOf()
    view.queued = [
      { queueId: 'p2', text: 'later', deferred: true },
      { queueId: 'p3', text: 'lost' },
    ]
    view.canSendNow = true
    applyEvent(view, ev('send_now', { sending: true }))
    expect(view.sendingNow).toBe(true)
    applyEvent(view, ev('updated', { ...sessionOf('S1', { state: 'ended' }) }))
    expect(view.queued).toEqual([{ queueId: 'p2', text: 'later', deferred: true }])
    expect(view.items).toEqual([])
    expect(view.sendingNow).toBe(false)
    expect(view.canSendNow).toBe(false)
  })
})

describe('compaction (PRD-21)', () => {
  const C = (trigger: CompactionTrigger, state?: 'pending' | 'failed'): Item =>
    state === undefined ? { type: 'compaction', trigger } : { type: 'compaction', trigger, state }

  it('compaction events fold like the core', () => {
    const view = viewOf()
    applyEvent(view, ev('compact_started', { trigger: 'manual' }))
    expect(view.items).toEqual([C('manual', 'pending')])
    applyEvent(view, ev('compact_ended', { ok: true }))
    expect(view.items).toEqual([C('manual')])
    expect('state' in view.items[0]!).toBe(false)

    const byHub = viewOf()
    applyEvent(byHub, ev('compact_started', { trigger: 'hub' }))
    expect(byHub.items).toEqual([C('hub', 'pending')])

    const failed = viewOf()
    applyEvent(failed, ev('compact_started', { trigger: 'manual' }))
    applyEvent(failed, ev('compact_ended', { ok: false }))
    expect(failed.items).toEqual([C('manual', 'failed')])

    const none = viewOf()
    none.items = [C('auto'), C('manual', 'failed')]
    applyEvent(none, ev('compact_ended', { ok: true }))
    applyEvent(none, ev('compact_ended', { ok: false }))
    expect(none.items).toEqual([C('auto'), C('manual', 'failed')])

    const two = viewOf()
    applyEvent(two, ev('compact_started', { trigger: 'auto' }))
    applyEvent(two, ev('compact_started', { trigger: 'auto' }))
    applyEvent(two, ev('compact_ended', { ok: true }))
    expect(two.items).toEqual([C('auto', 'pending'), C('auto')])
  })

  it('compaction events fold like the core when the turn ends', () => {
    const done = viewOf()
    done.items = [C('auto', 'pending')]
    applyEvent(done, ev('turn_ended', { reason: 'done' }))
    expect(done.items).toEqual([C('auto', 'failed')])

    const error = viewOf()
    error.items = [C('manual'), C('manual', 'pending')]
    applyEvent(error, ev('turn_ended', { reason: 'error', message: 'boom' }))
    expect(error.items).toEqual([
      C('manual'),
      C('manual', 'failed'),
      { type: 'notice', text: texts.turnError('boom') },
    ])
    expect(error.items[1]).toEqual({ type: 'compaction', trigger: 'manual', state: 'failed' })
    expect(texts.turnError('boom')).toBe('This turn failed: boom')

    const stopped = viewOf()
    stopped.items = [C('manual', 'pending')]
    applyEvent(stopped, ev('turn_ended', { reason: 'interrupted' }))
    expect(stopped.items).toEqual([C('manual', 'failed'), { type: 'notice', text: texts.interrupted }])
    expect(stopped.turnRunning).toBe(false)
  })

  it('compaction events fold like the core when the session ends', () => {
    const view = viewOf()
    view.items = [C('auto'), C('manual', 'pending')]
    applyEvent(view, ev('updated', { ...sessionOf('S1', { state: 'ended' }) }))
    expect(view.items).toEqual([C('auto'), C('manual', 'failed')])
    expect(view.turnRunning).toBe(false)
  })

  it('dropped commands leave no not sent', () => {
    const view = viewOf()
    applyEvent(
      view,
      ev('prompt_queued', { queueId: 'p3', text: '/compact', command: { name: 'compact' } }),
    )
    applyEvent(view, ev('prompt_queued', { queueId: 'p4', text: 'later' }))
    expect(view.queued).toEqual([
      { queueId: 'p3', text: '/compact', command: { name: 'compact' } },
      { queueId: 'p4', text: 'later' },
    ])
    expect('command' in view.queued[1]!).toBe(false)

    applyEvent(view, ev('prompt_dropped', { queueId: 'p3' }))
    expect(view.queued).toEqual([{ queueId: 'p4', text: 'later' }])
    expect(view.items).toEqual([])

    applyEvent(view, ev('prompt_dropped', { queueId: 'p4' }))
    expect(view.queued).toEqual([])
    expect(view.items).toEqual([{ type: 'user', text: 'later', sent: false }])
  })

  it('compaction busy', () => {
    const busy = (items: Item[], queued: QueuedPrompt[] = []) => {
      const view = viewOf()
      view.items = items
      view.queued = queued
      return compactionBusy(view)
    }
    expect(busy([], [{ queueId: 'p1', text: '/compact', command: { name: 'compact' } }])).toBe(true)
    expect(busy([], [{ queueId: 'p1', text: '/compact' }])).toBe(false)
    expect(busy([C('manual', 'pending')])).toBe(true)
    expect(busy([C('auto', 'pending')])).toBe(false)
    expect(busy([C('hub', 'pending')])).toBe(true)
    expect(busy([C('manual', 'failed')])).toBe(false)
    expect(busy([C('manual')])).toBe(false)
    expect(busy([])).toBe(false)
  })
})
