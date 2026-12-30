let closeOpen: (() => void) | null = null

export function opened(close: () => void) {
  const before = closeOpen
  closeOpen = close
  if (before !== close) before?.()
}

export function closed(close: () => void) {
  if (closeOpen === close) closeOpen = null
}
