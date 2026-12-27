// Which InfoTip is open: one at a time.
let closeOpen: (() => void) | null = null

/** The one that `close` closes is open now; the one before is closed. */
export function opened(close: () => void) {
  const before = closeOpen
  closeOpen = close
  if (before !== close) before?.()
}

/** The one that `close` closes is closed. */
export function closed(close: () => void) {
  if (closeOpen === close) closeOpen = null
}
