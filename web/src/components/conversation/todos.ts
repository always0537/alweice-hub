import type { InjectionKey, Ref } from 'vue'
import type { Item, TodoStatus } from '../../api'
import { texts } from '../../texts'

export interface TodoItem { text: string; status: 'pending' | 'in_progress' | 'completed' }
export interface TodoState {
  list: TodoItem[] | null
  changes: Map<number, TodoChange>
}
export type TodoChange =
  | { type: 'created'; count: number }
  | { type: 'one'; verb: 'added' | 'started' | 'completed' | 'removed'; text: string }
  | { type: 'many'; added: number; started: number; completed: number; removed: number }
  | { type: 'unchanged' }
  | { type: 'checked' }

export const todoStateKey: InjectionKey<Ref<TodoState>> = Symbol('todoState')

interface Entry {
  key: string
  text: string
  status: TodoStatus
}

type Verb = 'added' | 'started' | 'completed' | 'removed'

function diff(before: Entry[], after: Entry[]): TodoChange {
  const unmatched = new Map<string, number[]>()
  before.forEach((entry, index) => {
    const list = unmatched.get(entry.key)
    if (list) list.push(index)
    else unmatched.set(entry.key, [index])
  })
  const found: { verb: Verb; text: string }[] = []
  for (const entry of after) {
    const index = unmatched.get(entry.key)?.shift()
    if (index === undefined) {
      found.push({ verb: 'added', text: entry.text })
      continue
    }
    const old = before[index]
    if (old.status !== entry.status && entry.status !== 'pending') {
      const verb = entry.status === 'in_progress' ? 'started' : 'completed'
      found.push({ verb, text: entry.text })
    }
  }
  for (const indexes of unmatched.values()) {
    for (const index of indexes) found.push({ verb: 'removed', text: before[index].text })
  }
  if (found.length === 0) return { type: 'unchanged' }
  if (found.length === 1) return { type: 'one', verb: found[0].verb, text: found[0].text }
  const count = (verb: Verb) => found.filter((f) => f.verb === verb).length
  return {
    type: 'many',
    added: count('added'),
    started: count('started'),
    completed: count('completed'),
    removed: count('removed'),
  }
}

function changeOf(before: Entry[] | null, after: Entry[]): TodoChange {
  return before === null ? { type: 'created', count: after.length } : diff(before, after)
}

function overwrite(entry: Entry, given: { text: string | null; status: TodoStatus | null }) {
  if (given.text !== null) entry.text = given.text
  if (given.status !== null) entry.status = given.status
}

export function todoState(items: Item[]): TodoState {
  let written: Entry[] | null = null
  let tasks: Entry[] | null = null
  let latest: 'written' | 'tasks' | null = null
  const changes = new Map<number, TodoChange>()

  for (const [index, item] of items.entries()) {
    if (item.type !== 'tool' || item.ok !== true || item.todos == null) continue
    const { op, items: given } = item.todos
    if (op === 'read') {
      changes.set(index, { type: 'checked' })
      continue
    }
    if (op === 'replace') {
      const after = given.map((g) => ({
        key: g.text ?? '',
        text: g.text ?? '',
        status: g.status ?? 'pending',
      }))
      changes.set(index, changeOf(written, after))
      written = after
      latest = 'written'
      continue
    }
    const before: Entry[] | null = tasks
    const after: Entry[] = (tasks ?? []).map((entry) => ({ ...entry }))
    let applied = false
    for (const g of given) {
      if (g.id === null) continue
      const at = after.findIndex((entry) => entry.key === g.id)
      if (op === 'add') {
        if (at < 0) after.push({ key: g.id, text: g.text ?? '', status: g.status ?? 'pending' })
        else overwrite(after[at], g)
        applied = true
      } else if (at >= 0) {
        if (op === 'remove') after.splice(at, 1)
        else overwrite(after[at], g)
        applied = true
      }
    }
    if (!applied) {
      changes.set(index, { type: 'unchanged' })
      continue
    }
    changes.set(index, changeOf(before, after))
    tasks = after
    latest = 'tasks'
  }

  const current: Entry[] | null =
    latest === 'written' ? written : latest === 'tasks' ? tasks : null
  return {
    list: current === null ? null : current.map(({ text, status }) => ({ text, status })),
    changes,
  }
}

export function todoChangeText(change: TodoChange): string {
  switch (change.type) {
    case 'created':
      return texts.todoCreated(change.count)
    case 'one': {
      const word = {
        added: texts.todoAdded,
        started: texts.todoStarted,
        completed: texts.todoCompleted,
        removed: texts.todoRemoved,
      }[change.verb]
      return word(change.text)
    }
    case 'many': {
      const parts: string[] = []
      if (change.completed > 0) parts.push(texts.todoManyCompleted(change.completed))
      if (change.started > 0) parts.push(texts.todoManyStarted(change.started))
      if (change.added > 0) parts.push(texts.todoManyAdded(change.added))
      if (change.removed > 0) parts.push(texts.todoManyRemoved(change.removed))
      return texts.todoMany(parts)
    }
    case 'unchanged':
      return texts.todoUnchanged
    case 'checked':
      return texts.todoChecked
  }
}
