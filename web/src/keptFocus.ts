import { nextTick, onBeforeUpdate, onUpdated, type Ref } from 'vue'

let kept: HTMLElement | null = null

export function useKeptFocus(el: Readonly<Ref<HTMLElement | null>>): void {
  let had = false
  onBeforeUpdate(() => {
    had = el.value?.contains(document.activeElement) ?? false
  })
  onUpdated(async () => {
    if (!had) return
    await nextTick()
    const now = document.activeElement
    const isLost = now === null || now === document.body
    const isFurtherOut = now !== null && now === kept && now.contains(el.value)
    if (!isLost && !isFurtherOut) return
    el.value?.focus({ preventScroll: true })
    kept = el.value
  })
}
