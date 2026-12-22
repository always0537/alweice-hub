// Edits as a save sends them (PRD-40): what of the text on the disk is replaced with what.
import { ChangeSet, type Text } from '@codemirror/state'
import type { EditChange } from './api'

const isHigh = (unit: number) => unit >= 0xd800 && unit < 0xdc00
const isLow = (unit: number) => unit >= 0xdc00 && unit < 0xe000

/** What makes `after` of `before`: all between what they start and end with alike. */
export function spanOf(before: Text, after: Text): ChangeSet {
  const a = before.toString()
  const b = after.toString()
  const most = Math.min(a.length, b.length)
  let start = 0
  while (start < most && a.charCodeAt(start) === b.charCodeAt(start)) start++
  let end = 0
  while (
    end < most - start &&
    a.charCodeAt(a.length - 1 - end) === b.charCodeAt(b.length - 1 - end)
  ) {
    end++
  }
  if (start === a.length && start === b.length) return ChangeSet.empty(a.length)
  return ChangeSet.of(
    { from: start, to: a.length - end, insert: after.slice(start, b.length - end) },
    a.length,
  )
}

/** Whether `at` is in the middle of a character of two code units. */
function inCharacter(text: Text, at: number): boolean {
  if (at <= 0 || at >= text.length) return false
  const two = text.sliceString(at - 1, at + 1)
  return isHigh(two.charCodeAt(0)) && isLow(two.charCodeAt(1))
}

/**
 * `changes`, which make `after` of `before`, for the body of a save. A change that would cut a
 * character in two takes in the whole character (typing 😁 over 😀 changes only the second half):
 * JSON cannot hold half of one.
 */
export function wireOf(changes: ChangeSet, before: Text, after: Text): EditChange[] {
  const ranges: { from: number; to: number; fromNew: number; toNew: number }[] = []
  changes.iterChanges((from, to, fromNew, toNew) => {
    // What is next to a change is the same in both texts, so both ends move by the same.
    if (inCharacter(before, from) || inCharacter(after, fromNew)) {
      from--
      fromNew--
    }
    if (inCharacter(before, to) || inCharacter(after, toNew)) {
      to++
      toNew++
    }
    const last = ranges.at(-1)
    if (last && from <= last.to) {
      last.to = to
      last.toNew = toNew
    } else {
      ranges.push({ from, to, fromNew, toNew })
    }
  })
  return ranges.map((r) => ({
    from: r.from,
    to: r.to,
    insert: after.sliceString(r.fromNew, r.toNew),
  }))
}
