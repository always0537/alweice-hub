/** Android's keyboard composes every word, and it stays composed until the field loses the focus. */
export function finishComposition(field: HTMLTextAreaElement): void {
  unheard(() => {
    field.blur()
    field.focus({ preventScroll: true })
  })
}

/** xterm.js empties its field when it hears `blur`, before it has sent what was composed. */
function unheard(moveFocus: () => void): void {
  const stop = (e: Event) => e.stopPropagation()
  for (const type of ['blur', 'focus']) document.addEventListener(type, stop, true)
  moveFocus()
  for (const type of ['blur', 'focus']) document.removeEventListener(type, stop, true)
}

export const isLatin = (text: string): boolean => /^[\x20-\x7e]+$/.test(text)

export function actsAfterComposition(field: HTMLTextAreaElement): (act: () => void) => void {
  let composed: string | null = null
  let waiting: (() => void)[] = []
  field.addEventListener('compositionstart', () => (composed = ''))
  field.addEventListener('compositionupdate', (e) => (composed = e.data))
  field.addEventListener('compositionend', () => {
    composed = null
    const acts = waiting
    waiting = []
    // xterm.js sends what was composed in a timeout of its own, made before this one.
    setTimeout(() => acts.forEach((act) => act()))
  })
  return (act) => {
    if (composed === null) {
      act()
      return
    }
    waiting.push(act)
    if (isLatin(composed)) finishComposition(field)
  }
}
