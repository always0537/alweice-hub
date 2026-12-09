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
