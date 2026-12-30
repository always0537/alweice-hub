// Whether it is open is kept here: jsdom and older browsers can't read :popover-open.
import { nextTick, onBeforeUnmount, ref, type Ref } from 'vue'

export function useAnchoredPopover(
  button: Readonly<Ref<HTMLElement | null>>,
  panel: Readonly<Ref<HTMLElement | null>>,
  placeFor: (anchor: DOMRect) => Record<string, string>,
  focusOnOpen: () => HTMLElement | null | undefined | 'stay' = () => null,
  staysOpen: () => boolean = () => false,
  /** The browser tells of a scroll later than it does it: maybe only after the panel opened. */
  staysWhileInPlace = false,
) {
  const open = ref(false)
  const place = ref<Record<string, string>>({})
  let openedAt: DOMRect | undefined

  async function show() {
    if (open.value) return
    openedAt = button.value!.getBoundingClientRect()
    place.value = placeFor(openedAt)
    open.value = true
    panel.value?.showPopover()
    await nextTick()
    const to = focusOnOpen() ?? panel.value
    if (to !== 'stay') to?.focus()
  }

  function hide(refocus: boolean) {
    if (!open.value) return
    open.value = false
    panel.value?.hidePopover()
    if (refocus) button.value?.focus()
  }

  function onEscape(e: KeyboardEvent): boolean {
    if (e.key !== 'Escape' || !open.value) return false
    e.preventDefault()
    e.stopPropagation()
    hide(true)
    return true
  }

  function inside(target: EventTarget | null) {
    return (
      target instanceof Node &&
      (button.value?.contains(target) === true || panel.value?.contains(target) === true)
    )
  }
  function onPointerDown(e: PointerEvent) {
    if (open.value && !staysOpen() && !inside(e.target)) hide(false)
  }
  function onFocusOut(e: FocusEvent) {
    if (!open.value || staysOpen()) return
    if (e.relatedTarget !== null && !inside(e.relatedTarget)) hide(false)
  }
  function isInPlace() {
    const now = button.value?.getBoundingClientRect()
    return now?.left === openedAt?.left && now?.top === openedAt?.top
  }
  // A resize's target is the window, not a node.
  function onScroll(e: Event) {
    if (!open.value) return
    if (e.target instanceof Node && button.value && !e.target.contains(button.value)) return
    if (staysWhileInPlace && e.type === 'scroll' && isInPlace()) return
    hide(false)
  }
  document.addEventListener('pointerdown', onPointerDown, true)
  window.addEventListener('scroll', onScroll, true)
  window.addEventListener('resize', onScroll)
  onBeforeUnmount(() => {
    document.removeEventListener('pointerdown', onPointerDown, true)
    window.removeEventListener('scroll', onScroll, true)
    window.removeEventListener('resize', onScroll)
  })

  return { open, place, show, hide, onEscape, onFocusOut }
}
