// A tab dragged to another place of the main area (PRD-42 I7): which one, over what, and what a drop
// there does. Only a tab of this window is known here, by a note taken as its drag starts; what is
// dragged in from anywhere else is `setTabDragHooks`'s to know and to take, and is never read here.
//
// Not on phones and tablets, but for the order of the tabs of one bar.
import { computed, nextTick, readonly, ref, type Ref, shallowRef } from 'vue'
import { touchPrimary } from '../touch'
import { moveTab, parts, type PartId, tabKey, type Target } from './tabs'

export const TAB_TYPE = 'application/x-alweice-tab'

export interface TabDragHooks {
  start?(e: DragEvent, key: string): void
  /** Once for each `start`, also when nobody took the tab. */
  end?(e: DragEvent, key: string): void
  /** Whether what is dragged in from outside this window can be dropped here. */
  accepts?(e: DragEvent): boolean
  drop?(e: DragEvent, to: Target): void
}
let hooks: TabDragHooks | null = null
export function setTabDragHooks(h: TabDragHooks | null): void {
  hooks = h
}

/**
 * The tab whose menu was asked for, and where on the page. The browser's own menu is kept away, as
 * it would lie over this one; nothing draws this one yet (PRD42-S6a does).
 */
export const tabMenu: Ref<{ key: string; x: number; y: number } | null> = ref(null)

const source = shallowRef<string | null>(null)
/** The key of this window's tab being dragged. */
export const draggedTab: Readonly<Ref<string | null>> = source

const target = shallowRef<Target | null>(null)
/** Where what is dragged would go if it was dropped now. */
export const dropTarget: Readonly<Ref<Target | null>> = target

const mine = ref(false)
const asked = ref(false)
/**
 * Every part's content has a layer over it: what is dragged over a frame would be told to the
 * frame's own page only.
 */
export const partsCovered: Readonly<Ref<boolean>> = readonly(computed(() => mine.value || asked.value))
/** Puts that layer there, or takes it away, for a tab dragged in another window. */
export function coverParts(on: boolean): void {
  asked.value = on && !touchPrimary()
  if (!on && source.value === null) target.value = null
}

export function startTabDrag(e: DragEvent, key: string): void {
  source.value = key
  if (e.dataTransfer) {
    // Firefox starts a drag only with some data set.
    e.dataTransfer.setData(TAB_TYPE, '')
    e.dataTransfer.effectAllowed = 'move'
  }
  // Chrome ends a drag at once when the page changes under the pointer as it starts.
  if (!touchPrimary()) {
    setTimeout(() => {
      if (source.value !== null) mine.value = true
    })
  }
  window.addEventListener('pointermove', onLost)
  hooks?.start?.(e, key)
}

/** The drag is over: dropped, or `dragend`. After a drop here, that one tells nothing new. */
export function endTabDrag(e: DragEvent): void {
  const key = source.value
  if (key === null) return
  source.value = null
  target.value = null
  mine.value = false
  window.removeEventListener('pointermove', onLost)
  hooks?.end?.(e, key)
}
// A tab that went meanwhile gets no `dragend`. No pointer moves during a drag: one that does says it
// is over.
const onLost = () => endTabDrag(new DragEvent('dragend'))

function takes(e: DragEvent, id: PartId): boolean {
  const key = source.value
  if (key === null) return !touchPrimary() && (hooks?.accepts?.(e) ?? false)
  if (!touchPrimary()) return true
  return parts.value.some((p) => p.id === id && p.tabs.some((t) => tabKey(t) === key))
}

/**
 * For what is not taken: the browser would leave the Hub to open a file dropped here. Not where it
 * is typed (an editor, a field): those take files and text by themselves.
 */
export function refuseDrag(e: DragEvent): void {
  const at = e.composedPath()[0]
  const el = at instanceof Element ? at : at instanceof Node ? at.parentElement : null
  if (e.defaultPrevented || el?.closest('input, textarea, [contenteditable=true]')) return
  e.preventDefault()
  if (e.dataTransfer) e.dataTransfer.dropEffect = 'none'
}

const isSame = (a: Target | null, b: Target) =>
  a?.part === b.part &&
  ('side' in a ? a.side : a.index) === ('side' in b ? b.side : b.index)

export function dragTabOver(e: DragEvent, to: Target): void {
  if (!takes(e, to.part)) {
    refuseDrag(e)
    return
  }
  e.preventDefault()
  if (e.dataTransfer) e.dataTransfer.dropEffect = 'move'
  if (!isSame(target.value, to)) target.value = to
}

/** The pointer left what it was over in part `id`, unless only for something inside that. */
export function dragTabOut(e: DragEvent, id: PartId): void {
  const from = e.currentTarget as Node
  if (e.relatedTarget instanceof Node && from.contains(e.relatedTarget)) return
  if (target.value?.part === id) target.value = null
}

export function dropTab(e: DragEvent, to: Target): void {
  if (!takes(e, to.part)) {
    refuseDrag(e)
    return
  }
  e.preventDefault()
  const key = source.value
  target.value = null
  if (key === null) {
    hooks?.drop?.(e, to)
    return
  }
  moveTab(key, to)
  // Not left to `dragend`: moved to another part, the button dragged is gone and gets none.
  endTabDrag(e)
  void focusTab(key)
}

async function focusTab(key: string): Promise<void> {
  await nextTick()
  // A conversation with a draft takes the focus to its input in the tick after it is drawn.
  await nextTick()
  for (const b of document.querySelectorAll<HTMLElement>('[data-part-box] [data-key]')) {
    if (b.dataset.key === key) b.focus()
  }
}
