// The agent's to-do list, worked out from a conversation's items, and what each to-do call
// changed. A plain function of the items: it reads no DOM, no clock and no state, and never
// changes its input.
//
// The rules:
// - Only tool items with `ok === true` and `todos` not `null` are applied. A call that failed or
//   has no result yet changes nothing and gets no entry in `changes`. The item's tool kind is
//   not looked at.
// - Two lists are kept apart: the `replace` list (a whole list each time, items without ids) and
//   the task list (`add`, `update`, `remove`, items matched by id, in the order of their first
//   `add`). `list` is the one changed most recently: by the latest `replace`, `add`, or
//   `update`/`remove` that matched an id. `read` and skipped calls do not count. `list` is
//   `null` while neither list exists.
// - `read` only checks the list: its change is `checked` and nothing else happens.
// - `update` sets the fields that are not `null`. An `update` or `remove` whose id was never
//   added (made by a subagent, or before the history starts) is skipped: `unchanged`. An `add`
//   with an id already in the list overwrites that entry's name and status in place.
// - A change compares the same list before and after the call. Entries are matched by id in the
//   task list, and by name in the `replace` list (equal names paired in order, so a renamed
//   entry is one removed and one added). An entry only after is `added`, only before is
//   `removed`; one in both whose status became `in_progress` is `started`, `completed` is
//   `completed` (back to `pending`, or a new name under the same id, is no change). The first
//   time a list is applied the change is `created` with its length. One change in total is
//   `one` (named after the call, or before it for `removed`), more is `many`, none `unchanged`.
import type { InjectionKey, Ref } from 'vue'
import type { Item, TodoStatus } from '../../api'
import { texts } from '../../texts'

export interface TodoItem { text: string; status: 'pending' | 'in_progress' | 'completed' }
export interface TodoState {
  list: TodoItem[] | null // the current list; null while no to-do was ever seen
  changes: Map<number, TodoChange> // keyed by the to-do tool item's index in items
}
export type TodoChange =
  | { type: 'created'; count: number }
  | { type: 'one'; verb: 'added' | 'started' | 'completed' | 'removed'; text: string }
  | { type: 'many'; added: number; started: number; completed: number; removed: number }
  | { type: 'unchanged' }
  | { type: 'checked' } // op is read

/**
 * The conversation's to-do state: the conversation view works it out once (`todoState` of its
 * items, as a computed ref, so it follows them) and provides it under this key. A part mounted
 * without it (a tool card on its own) takes `todoState([])`: no list and no changes.
 */
export const todoStateKey: InjectionKey<Ref<TodoState>> = Symbol('todoState')

interface Entry {
  key: string
  text: string
  status: TodoStatus
}

type Verb = 'added' | 'started' | 'completed' | 'removed'

/** What changed from `before` to `after`, entries paired by `key` in order. */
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

/** The change from `before` (`null` when the list did not exist yet) to `after`. */
function changeOf(before: Entry[] | null, after: Entry[]): TodoChange {
  return before === null ? { type: 'created', count: after.length } : diff(before, after)
}

/** Sets the fields of `entry` that `given` has. */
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

/** The words for a change, as PRD-11 has them. The names are put in as they are. */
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
