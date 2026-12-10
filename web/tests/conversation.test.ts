// Applying a session's events to its conversation, the way the core folds them.
import { describe, expect, it } from 'vitest'
import type { Item, ItemsView, ToolTodos } from '../src/api'
import { applyEvent } from '../src/conversation'
import type { SessionEvent } from '../src/events'
import { texts } from '../src/texts'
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

    // A result without new values keeps what the call gave.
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

    // One with values replaces them; the output is written; truncated stays once set.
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

    // Older events without the new fields: null and false.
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

    // The call's todos go on the card; a result with null or none keeps them.
    applyEvent(view, call('t1', replace))
    expect(view.items[0]).toMatchObject({ todos: replace })
    applyEvent(view, ev('tool_result', { toolCallId: 't1', ok: true, ...nulls, todos: null }))
    expect(view.items[0]).toMatchObject({ ok: true, todos: replace })
    applyEvent(view, ev('tool_result', { toolCallId: 't1', ok: true }))
    expect(view.items[0]).toMatchObject({ todos: replace })

    // An older call without todos: null; the result's are taken.
    applyEvent(view, call('t2'))
    expect(view.items[1]).toMatchObject({ todos: null })
    applyEvent(view, ev('tool_result', { toolCallId: 't2', ok: true, todos: add }))
    expect(view.items[1]).toMatchObject({ todos: add })

    // A result's todos replace the call's.
    applyEvent(view, call('t3', replace))
    applyEvent(view, ev('tool_result', { toolCallId: 't3', ok: true, todos: add }))
    expect(view.items[2]).toMatchObject({ todos: add })
  })

  it('notices of an ended turn have no kind; a resumed one fits the items', () => {
    const view = viewOf()
    applyEvent(view, ev('turn_ended', { reason: 'interrupted' }))
    applyEvent(view, ev('turn_ended', { reason: 'error', message: 'boom' }))
    applyEvent(view, ev('turn_ended', { reason: 'done' }))
    expect(view.items).toEqual([
      { type: 'notice', text: texts.interrupted },
      { type: 'notice', text: texts.turnError('boom') },
    ])
    const resumed: Item = { type: 'notice', text: 'Resumed this conversation.', kind: 'resumed' }
    view.items.unshift(resumed)
    expect(view.items[0]).toEqual(resumed)
  })

  it('thinking folds like the core', () => {
    const view = viewOf()
    const think = (messageId: string, delta: string) => ev('thinking', { messageId, delta })
    applyEvent(view, think('m3', 'A'))
    applyEvent(view, think('m3', 'B'))
    applyEvent(view, think('m4', 'C'))
    applyEvent(view, think('m4', 'D'))
    expect(view.items).toEqual([{ type: 'thinking', text: 'AB\n\nCD', messageId: 'm4' }])

    // Text and thinking are never joined to each other.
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

  it('usage follows the latest report', () => {
    const view = viewOf()
    expect(view.usage).toBeUndefined()
    applyEvent(view, ev('usage', { used: 46210, size: 200000 }))
    expect(view.usage).toEqual({ used: 46210, size: 200000 })
    // A report of 0 is shown as it is.
    applyEvent(view, ev('usage', { used: 0, size: 200000 }))
    expect(view.usage).toEqual({ used: 0, size: 200000 })
    // A switch keeps the last report until the agent reports again.
    applyEvent(view, ev('model_changed', { model: 'opus' }))
    expect(view.model).toBe('opus')
    expect(view.usage).toEqual({ used: 0, size: 200000 })
    applyEvent(view, ev('updated', { ...sessionOf('S1', { state: 'ended' }) }))
    expect(view.usage).toBeNull()
  })
})
