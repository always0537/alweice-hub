/** The tab that a key pressed on the tab `at` goes to; `undefined` for a key that goes nowhere. */
export function tabAfter<T>(e: KeyboardEvent, tabs: T[], at: T): T | undefined {
  // Alt and an arrow is the browser's own Back.
  if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return undefined
  const here = tabs.indexOf(at)
  const to = { ArrowLeft: here - 1, ArrowRight: here + 1, Home: 0, End: -1 }[e.key]
  if (to === undefined) return undefined
  e.preventDefault()
  return tabs.at(to % tabs.length)
}
