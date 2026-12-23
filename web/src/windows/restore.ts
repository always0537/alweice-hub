// The group of windows closed last comes back (PRD-42 I10, ADR-42-3), from nothing but the records
// its windows kept of themselves: its main window's tabs are where a new main window starts, while
// there is no other one.
import { sessionPath } from '../paths'
import { partsIn } from '../workspace/parts'
import { type Layout, type Tab, tabKey } from '../workspace/tabs'
import { me } from './me'
import { isOpen } from './messages'
import {
  dropGroup,
  dropRecord,
  groupRecords,
  putRecord,
  readRecord,
  recordsKept,
  sameKey,
  type WindowRecord,
  withoutTabs,
} from './records'

/** The group whose main window was closed last; one that crashed did not say when. */
function closedLast(): string | null {
  let last: { group: string; at: number } | null = null
  for (const group of recordsKept().keys()) {
    const main = groupRecords(group).get('main')
    if (!main) continue
    const at = main.left ?? main.at
    if (last === null || at > last.at) last = { group, at }
  }
  return last?.group ?? null
}

const tabsOf = (record: WindowRecord): Tab[] => partsIn(record.layout.root).flatMap((p) => p.tabs)

/** The conversation whose address `path` is, in a detached window of `group`. */
function holderOf(group: string, path: string): { id: string; key: string } | null {
  for (const [id, record] of groupRecords(group)) {
    if (id === 'main') continue
    const tab = tabsOf(record).find(
      (t) => t.kind === 'session' && sessionPath(t.machine, t.id) === path,
    )
    if (tab) return { id, key: tabKey(tab) }
  }
  return null
}

/** Window `id`, which is not open, has the tabs `keys` no longer; without any it is not to open. */
function takeOut(id: string, record: WindowRecord, keys: ReadonlySet<string>): WindowRecord | null {
  const left = withoutTabs(record, keys)
  if (left === null) dropRecord(id)
  else if (left !== record) putRecord(id, left)
  return left
}

/**
 * For a new main window at the address `path`: what to do once it is known that there is no other
 * one. `join` makes this window the main one of the group it is given. The answer is what this
 * window starts from; `null` when there is no group. Asks at once, for no longer than the question
 * for other main windows takes.
 */
export function findLastGroup(
  path: string,
): (join: (group: string) => void) => Promise<Layout | null> {
  const group = closedLast()
  const holder = group === null ? null : holderOf(group, path)
  const holding = holder && isOpen(holder.id, { group: group! })
  return async (join) => {
    const isHeld = await holding
    if (group !== null) join(group)
    void dropOthers()
    if (group === null) return null
    const kept = holder && !isHeld ? readRecord(holder.id) : null
    // The address opens it here.
    if (kept) takeOut(holder!.id, kept, new Set([sameKey(holder!.key)]))
    return readRecord('main')?.layout ?? null
  }
}

/** Forgets the other groups, unless somebody of them is still there. */
async function dropOthers(): Promise<void> {
  const others = [...recordsKept()].filter(([group]) => group !== me.value?.group)
  await Promise.all(
    others.map(async ([group, ids]) => {
      const there = await Promise.all(ids.map((id) => isOpen(id, { group })))
      if (!there.includes(true)) dropGroup(group)
    }),
  )
}
