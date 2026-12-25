import { nextTick, onBeforeUpdate, onUpdated, type Ref } from 'vue'

/** Where it was put last. */
let kept: HTMLElement | null = null

/**
 * Keeps the focus in `el` (which needs a `tabindex`) when an update of the component takes the
 * element that had it away: a button replaced by what its press led to. Of components inside one
 * another, all updated at once, the innermost gets it.
 */
export function useKeptFocus(el: Readonly<Ref<HTMLElement | null>>): void {
  let had = false
  onBeforeUpdate(() => {
    had = el.value?.contains(document.activeElement) ?? false
  })
  onUpdated(async () => {
    if (!had) return
    // Whatever put it somewhere on purpose goes first.
    await nextTick()
    const now = document.activeElement
    const isLost = now === null || now === document.body
    const isFurtherOut = now !== null && now === kept && now.contains(el.value)
    if (!isLost && !isFurtherOut) return
    el.value?.focus({ preventScroll: true })
    kept = el.value
  })
}
