// A popover panel opened by a button and placed next to it (the conversation's "⋯" details, the
// sidebar's view options). Whether it is open is kept here: jsdom and older browsers can't read
// :popover-open. Escape and a click or a focus elsewhere close it; Escape gives the focus back to
// the button. It is placed where the button was, so once the page, or a box the button is in,
// scrolls or resizes, it closes rather than float away; other scrolling is fine.
import { nextTick, onBeforeUnmount, ref, type Ref } from 'vue'

export function useAnchoredPopover(
  button: Readonly<Ref<HTMLElement | null>>,
  panel: Readonly<Ref<HTMLElement | null>>,
  /** Where the panel goes (its `style`), given the button's box. */
  placeFor: (anchor: DOMRect) => Record<string, string>,
  /** What gets the focus once it is open; the panel when nothing. `stay`: it stays where it is. */
  focusOnOpen: () => HTMLElement | null | undefined | 'stay' = () => null,
  /** While it answers `true` (a question asked over the panel), nothing elsewhere closes it. */
  staysOpen: () => boolean = () => false,
  /**
   * A scroll that did not move the button since it opened does not close it. The browser tells of a
   * scroll later than it does it: the one that brought the button into view, as it got the focus,
   * can be told of only after the key that opened the panel.
   */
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

  /** Closes it on Escape, the focus back on the button; answers whether it did. */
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
  /** For the panel's `focusout`: a focus outside the button and the panel closes it. */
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
