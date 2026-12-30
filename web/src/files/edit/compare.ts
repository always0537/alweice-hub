import { effectScope, reactive, watch } from 'vue'
import type { EditDoc } from './edits'

interface Comparison {
  seen: string | null
  stopWatch: () => void
}

const open = reactive(new WeakMap<EditDoc, Comparison>())

const isChanged = ({ notice }: EditDoc) =>
  notice?.kind === 'changed' || notice?.next?.kind === 'changed'

export function comparing(doc: EditDoc): boolean {
  return isChanged(doc) && open.has(doc)
}

export function openCompare(doc: EditDoc): void {
  if (!isChanged(doc) || open.has(doc)) return
  // Detached: a watch made while a component is set up would stop with that component.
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

export function seenHash(doc: EditDoc): string | null {
  return open.get(doc)?.seen ?? null
}

export function setSeen(doc: EditDoc, hash: string | null): void {
  const comparison = open.get(doc)
  if (comparison) comparison.seen = hash
}
