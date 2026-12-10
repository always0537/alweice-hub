// The to-do list and its changes, worked out from a conversation's items.
import { describe, expect, it } from 'vitest'
import type { Item, TodoStatus, ToolTodos } from '../src/api'
import { todoChangeText, todoState, type TodoChange } from '../src/components/conversation/todos'

type Ok = boolean | null
const tool = (todos: ToolTodos | null, ok: Ok = true): Item => ({
  type: 'tool',
  title: 'todo',
  ok,
  kind: 'other',
  todos,
})
const W = (list: [string, TodoStatus][], ok: Ok = true) =>
  tool({ op: 'replace', items: list.map(([text, status]) => ({ id: null, text, status })) }, ok)
const C = (id: string, text: string, ok: Ok = true) =>
  tool({ op: 'add', items: [{ id, text, status: 'pending' }] }, ok)
const U = (id: string, status: TodoStatus | null, text: string | null = null) =>
  tool({ op: 'update', items: [{ id, text, status }] })
const D = (id: string) => tool({ op: 'remove', items: [{ id, text: null, status: null }] })
const G = () => tool({ op: 'read', items: [] })
const user = (text: string): Item => ({ type: 'user', text })
const say = (text: string): Item => ({ type: 'assistant', text })

const one = (verb: 'added' | 'started' | 'completed' | 'removed', text: string): TodoChange => ({
  type: 'one',
  verb,
  text,
})

describe('todoState', () => {
  it('no todos, no list', () => {
    expect(todoState([])).toEqual({ list: null, changes: new Map() })
    const other: Item = { type: 'tool', title: 'Read a.rs', ok: true, kind: 'read', todos: null }
    expect(todoState([user('hi'), say('ok'), other])).toEqual({ list: null, changes: new Map() })
  })

  it('todo write replaces the list', () => {
    const items: Item[] = [
      user('go'),
      W([['A', 'pending'], ['B', 'pending']]),
      say('working'),
      W([['A', 'in_progress'], ['B', 'pending']]),
      W([['A', 'completed'], ['B', 'in_progress']]),
      W([['A', 'completed'], ['B', 'in_progress']]),
      W([['A', 'completed'], ['B', 'in_progress'], ['C', 'pending']]),
      W([['A', 'completed'], ['C', 'pending']]),
    ]
    const state = todoState(items)
    expect([...state.changes.entries()]).toEqual([
      [1, { type: 'created', count: 2 }],
      [3, one('started', 'A')],
      [4, { type: 'many', added: 0, started: 1, completed: 1, removed: 0 }],
      [5, { type: 'unchanged' }],
      [6, one('added', 'C')],
      [7, one('removed', 'B')],
    ])
    expect(state.list).toEqual([
      { text: 'A', status: 'completed' },
      { text: 'C', status: 'pending' },
    ])
    expect(todoState(items.slice(0, 2)).list).toEqual([
      { text: 'A', status: 'pending' },
      { text: 'B', status: 'pending' },
    ])
  })

  it('todo write matches by name', () => {
    const state = todoState([
      W([['A', 'pending'], ['A', 'pending']]),
      W([['A', 'completed'], ['A', 'pending']]),
      W([['B', 'completed'], ['A', 'pending']]),
      W([['B', 'pending'], ['A', 'pending']]),
    ])
    expect(state.changes.get(1)).toEqual(one('completed', 'A'))
    // A rename is one removed and one added.
    expect(state.changes.get(2)).toEqual({
      type: 'many',
      added: 1,
      started: 0,
      completed: 0,
      removed: 1,
    })
    // Back to pending is no change.
    expect(state.changes.get(3)).toEqual({ type: 'unchanged' })
  })

  it('task calls build the list', () => {
    const items: Item[] = [
      C('1', 'A'),
      C('2', 'B'),
      U('1', 'in_progress'),
      U('1', 'completed'),
      D('2'),
      U('1', null, 'A2'),
    ]
    const state = todoState(items)
    expect(todoState(items.slice(0, 1)).list).toEqual([{ text: 'A', status: 'pending' }])
    expect(todoState(items.slice(0, 2)).list).toEqual([
      { text: 'A', status: 'pending' },
      { text: 'B', status: 'pending' },
    ])
    expect([...state.changes.entries()]).toEqual([
      [0, { type: 'created', count: 1 }],
      [1, one('added', 'B')],
      [2, one('started', 'A')],
      [3, one('completed', 'A')],
      [4, one('removed', 'B')],
      // A new name under the same id is no change.
      [5, { type: 'unchanged' }],
    ])
    expect(state.list).toEqual([{ text: 'A2', status: 'completed' }])
  })

  it('adding an id again overwrites it in place', () => {
    const state = todoState([C('1', 'A'), C('2', 'B'), C('1', 'A again')])
    expect(state.changes.get(2)).toEqual({ type: 'unchanged' })
    expect(state.list).toEqual([
      { text: 'A again', status: 'pending' },
      { text: 'B', status: 'pending' },
    ])
  })

  it('reads only check', () => {
    expect(todoState([G()])).toEqual({ list: null, changes: new Map([[0, { type: 'checked' }]]) })
    const state = todoState([W([['A', 'pending']]), G()])
    expect(state.changes.get(1)).toEqual({ type: 'checked' })
    expect(state.list).toEqual([{ text: 'A', status: 'pending' }])
  })

  it('unknown task ids are skipped', () => {
    const before = todoState([U('9', 'completed'), D('9')])
    expect(before).toEqual({
      list: null,
      changes: new Map([
        [0, { type: 'unchanged' }],
        [1, { type: 'unchanged' }],
      ]),
    })
    const state = todoState([C('1', 'A'), U('9', 'completed'), D('9')])
    expect(state.changes.get(1)).toEqual({ type: 'unchanged' })
    expect(state.changes.get(2)).toEqual({ type: 'unchanged' })
    expect(state.list).toEqual([{ text: 'A', status: 'pending' }])
    // A skipped call does not make its list the latest.
    const mixed = todoState([C('1', 'X'), W([['A', 'pending']]), D('9')])
    expect(mixed.list).toEqual([{ text: 'A', status: 'pending' }])
  })

  it('failed calls change nothing', () => {
    const unreadable: Item = { type: 'tool', title: 'todo', ok: true, kind: 'other', todos: null }
    const older: Item = { type: 'tool', title: 'todo', ok: true }
    const state = todoState([
      W([['A', 'pending']]),
      W([['A', 'completed']], false),
      C('1', 'X', null),
      unreadable,
      older,
    ])
    expect([...state.changes.keys()]).toEqual([0])
    expect(state.list).toEqual([{ text: 'A', status: 'pending' }])
    expect(todoState([C('1', 'X', false), C('2', 'Y', null)])).toEqual({
      list: null,
      changes: new Map(),
    })
  })

  it('the latest list wins', () => {
    const items: Item[] = [W([['A', 'pending']]), C('1', 'X'), W([['A', 'completed']]), C('2', 'Y')]
    expect(todoState(items.slice(0, 2)).list).toEqual([{ text: 'X', status: 'pending' }])
    expect(todoState(items.slice(0, 3)).list).toEqual([{ text: 'A', status: 'completed' }])
    const state = todoState(items)
    expect(state.list).toEqual([
      { text: 'X', status: 'pending' },
      { text: 'Y', status: 'pending' },
    ])
    expect([...state.changes.entries()]).toEqual([
      [0, { type: 'created', count: 1 }],
      [1, { type: 'created', count: 1 }],
      [2, one('completed', 'A')],
      [3, one('added', 'Y')],
    ])
  })

  it('todoState is pure', () => {
    const items: Item[] = [W([['A', 'pending']]), C('1', 'X'), U('1', 'completed'), G()]
    const copy = structuredClone(items)
    const first = todoState(items)
    expect(todoState(items)).toEqual(first)
    expect(items).toEqual(copy)
    // The list handed out is not the one kept inside.
    first.list![0].text = 'changed'
    expect(todoState(items).list).toEqual([{ text: 'X', status: 'completed' }])
  })
})

describe('todoChangeText', () => {
  it('todo change texts', () => {
    const many = (added: number, started: number, completed: number, removed: number) =>
      todoChangeText({ type: 'many', added, started, completed, removed })
    expect(todoChangeText({ type: 'created', count: 5 })).toBe('Created 5 tasks')
    expect(todoChangeText({ type: 'created', count: 1 })).toBe('Created 1 task')
    expect(todoChangeText(one('added', 'Write <b>it</b>'))).toBe('Added: Write <b>it</b>')
    expect(todoChangeText(one('started', 'A'))).toBe('Started: A')
    expect(todoChangeText(one('completed', 'A'))).toBe('Completed: A')
    expect(todoChangeText(one('removed', 'A'))).toBe('Removed: A')
    expect(many(1, 1, 2, 0)).toBe('Tasks: 2 completed · 1 started · 1 added')
    expect(many(0, 1, 1, 0)).toBe('Tasks: 1 completed · 1 started')
    expect(many(2, 0, 0, 3)).toBe('Tasks: 2 added · 3 removed')
    expect(todoChangeText({ type: 'unchanged' })).toBe('Tasks unchanged')
    expect(todoChangeText({ type: 'checked' })).toBe('Checked tasks')
  })
})
