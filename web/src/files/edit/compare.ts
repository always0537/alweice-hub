// Which files others changed are being compared with the disk instead of edited (PRD-40). Kept
// beside the `EditDoc`, not in a view: a tab left and come back to still compares.
import { effectScope, reactive, watch } from 'vue'
import type { EditDoc } from './edits'

interface Comparison {
  /** The hash of what is shown of the disk; `null` while nothing is. */
  seen: string | null
  stopWatch: () => void
}

const open = reactive(new WeakMap<EditDoc, Comparison>())

const isChanged = ({ notice }: EditDoc) =>
  notice?.kind === 'changed' || notice?.next?.kind === 'changed'

/** Whether the middle of the file's frame is to be `CompareView` now. */
export function comparing(doc: EditDoc): boolean {
  return isChanged(doc) && open.has(doc)
}

export function openCompare(doc: EditDoc): void {
  if (!isChanged(doc) || open.has(doc)) return
  // Not only while a view shows it: once there is something else to settle first, the same file
  // changed again is not compared by itself. In a scope of its own, or it would end with the view.
  const scope = effectScope(true)
  open.set(doc, { seen: null, stopWatch: () => scope.stop() })
  scope.run(() =>
    watch(
      () => isChanged(doc),
      (changed) => {
        if (!changed) closeCompare(doc)
      },
      { flush: 'sync' },
    ),
  )
}

export function closeCompare(doc: EditDoc): void {
  open.get(doc)?.stopWatch()
  open.delete(doc)
}

/** What the user sees of the disk while comparing, and so decides about. */
export function seenHash(doc: EditDoc): string | null {
  return open.get(doc)?.seen ?? null
}

export function setSeen(doc: EditDoc, hash: string | null): void {
  const comparison = open.get(doc)
  if (comparison) comparison.seen = hash
}
