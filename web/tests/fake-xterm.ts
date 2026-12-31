import { actsAfterComposition } from '../src/terminal/composing'
import type { Size, Xterm, XtermEvents } from '../src/terminal/xterm'

export class FakeXterm implements Xterm {
  static last: FakeXterm | null = null
  readonly actionsAndByteCounts: (string | number)[] = []
  room: Size | null = { cols: 100, rows: 30 }
  below = 0
  isReadOnly = true
  isDisposed = false
  isFocused = false
  isFocusable = true
  isSlow = false
  applicationCursorKeys = false
  colors: unknown = null
  bracketedPaste = false
  selected = ''
  private written: (() => void)[] = []

  readonly afterComposition: (act: () => void) => void
  readonly field = document.createElement('textarea')

  constructor(host: HTMLElement, readonly on: XtermEvents) {
    host.append(this.field)
    this.field.addEventListener('input', () => on.data(this.field.value, false))
    this.field.addEventListener('compositionend', () =>
      setTimeout(() => on.data(this.field.value, false)),
    )
    this.field.addEventListener('blur', () => (this.field.value = ''))
    this.afterComposition = actsAfterComposition(this.field)
    FakeXterm.last = this
  }

  write(data: Uint8Array | string, done: () => void) {
    if (data.length > 0) this.actionsAndByteCounts.push(data.length)
    this.written.push(done)
    if (!this.isSlow) this.catchUp()
  }
  catchUp() {
    for (let done = this.written.shift(); done; done = this.written.shift()) done()
  }
  startOver({ cols, rows }: Size) {
    this.actionsAndByteCounts.push(`start ${cols}x${rows}`)
    this.below = 0
  }
  measure = () => this.room
  linesBelow = () => this.below
  showWithLinesBelow(lines: number) {
    this.below = lines
    this.actionsAndByteCounts.push(`below ${lines}`)
  }
  pixelsToCursorBottom = () => 0
  setColors(colors: unknown) {
    this.colors = colors
  }
  setReadOnly(isReadOnly: boolean) {
    this.isReadOnly = isReadOnly
  }
  setFocusable(isFocusable: boolean) {
    this.isFocusable = isFocusable
    this.field.disabled = !isFocusable
  }
  hasApplicationCursorKeys = () => this.applicationCursorKeys
  hasBracketedPaste = () => this.bracketedPaste
  selection = () => this.selected
  clearSelection() {
    this.selected = ''
    this.on.selectionMoved()
  }
  selectWordAt(x: number, y: number) {
    this.select(`the word at ${x},${y}`)
  }
  selectTo(x: number, y: number) {
    this.select(`up to ${x},${y}`)
  }
  private select(what: string) {
    this.selected = what
    this.on.selectionMoved()
  }
  selectionBox = () => (this.selected === '' ? null : { left: 20, top: 100, bottom: 116 })
  scrollBy(pixels: number) {
    this.actionsAndByteCounts.push(`scroll ${pixels}`)
  }
  focus() {
    this.isFocused = this.isFocusable
    this.field.focus()
  }
  dispose() {
    this.isDisposed = true
  }
}

export const openXterm = (host: HTMLElement, on: XtermEvents) =>
  Promise.resolve(new FakeXterm(host, on))
