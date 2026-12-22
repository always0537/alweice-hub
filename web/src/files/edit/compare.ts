// Which files others changed are being compared with the disk instead of edited (PRD-40). Kept
// beside the `EditDoc`, not in a view: a tab left and come back to still compares.
import { reactive } from 'vue'
import type { EditDoc } from './edits'

interface Comparison {
  /** The hash of what is shown of the disk; `null` while nothing is. */
  seen: string | null
}

const open = reactive(new WeakMap<EditDoc, Comparison>())

const isChanged = ({ notice }: EditDoc) =>
  notice?.kind === 'changed' || notice?.next?.kind === 'changed'

/** Whether the middle of the file's frame is to be `CompareView` now. */
export function comparing(doc: EditDoc): boolean {
  return isChanged(doc) && open.has(doc)
}

export function openCompare(doc: EditDoc): void {
  if (isChanged(doc)) open.set(doc, { seen: null })
}

export function closeCompare(doc: EditDoc): void {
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
