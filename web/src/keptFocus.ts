import { nextTick, onBeforeUpdate, onUpdated, type Ref } from 'vue'

/**
 * Keeps the focus in `el` (which needs a `tabindex`) when an update of the component takes the
 * element that had it away: a button replaced by what its press led to.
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
    if (now === null || now === document.body) el.value?.focus({ preventScroll: true })
  })
}
