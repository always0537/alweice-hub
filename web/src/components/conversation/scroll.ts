import type { InjectionKey, Ref } from 'vue'

// Where the reader is in a conversation: more than this far above the bottom counts as scrolled
// up (as in V1). Then new content does not pull them down, and Jump to latest shows.
export const SCROLLED_UP_PX = 120

/** The reader is further than SCROLLED_UP_PX above the bottom of `el`. */
export function isScrolledUp(el: {
  scrollHeight: number
  scrollTop: number
  clientHeight: number
}): boolean {
  return el.scrollHeight - el.scrollTop - el.clientHeight > SCROLLED_UP_PX
}

/**
 * What a picture card needs of the conversation's scrolling (PRD-24): the scrolling area, whether
 * the reader is scrolled up, and how to take them to the bottom. Without it (a card on its own)
 * the card corrects no scroll position.
 */
export const pictureScrollKey: InjectionKey<{
  scroller: Readonly<Ref<HTMLElement | null>>
  scrolledUp: Readonly<Ref<boolean>>
  toBottom: () => void
}> = Symbol('pictureScroll')
