// Applying a session's events to its conversation, the way the core folds them.
import { describe, expect, it } from 'vitest'
import type { ItemsView } from '../src/api'
import { applyEvent } from '../src/conversation'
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
      truncated: false,
    })
    applyEvent(view, ev('tool_result', { toolCallId: 't4', ok: true }))
    expect(view.items[3]).toMatchObject({ ok: true, title: 'Old', kind: null, output: null })
    expect(view.items[3]).toMatchObject({ truncated: false })
  })
})
