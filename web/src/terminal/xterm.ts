import type { ITheme } from '@xterm/xterm'
import { type TerminalColors, terminalColors } from './colors'
import { actsAfterComposition } from './composing'
import { openLink } from './links'
import { leaveAnswersToHub } from './quiet'
import { constructedStyles } from './styles'
import { type SelectionBox, touchSelection } from './touchSelection'

export interface Size {
  cols: number
  rows: number
}

export interface Xterm {
  write(data: Uint8Array | string, done: () => void): void
  startOver(size: Size): void
  measure(): Size | null
  linesBelow(): number
  showWithLinesBelow(lines: number): void
  pixelsToCursorBottom(): number
  setColors(colors: TerminalColors): void
  setReadOnly(isReadOnly: boolean): void
  setFocusable(isFocusable: boolean): void
  hasApplicationCursorKeys(): boolean
  hasBracketedPaste(): boolean
  selection(): string
  clearSelection(): void
  selectWordAt(x: number, y: number): void
  selectTo(x: number, y: number): void
  selectionBox(): SelectionBox | null
  scrollBy(pixels: number): void
  afterComposition(act: () => void): void
  focus(): void
  dispose(): void
}

export interface XtermEvents {
  data(data: string, isFromWheel: boolean): void
  copyKey(): void
  programCopies(data: string): void
  selectionMoved(): void
}

const FONT_SIZE = 13
const SCROLLBACK = 10_000

const themeOf = ({ fg, bg, selection }: TerminalColors): ITheme => ({
  foreground: fg,
  background: bg,
  cursor: fg,
  cursorAccent: bg,
  selectionBackground: selection,
})

const CLIPBOARD_CODE = 52

const isCtrl = (e: KeyboardEvent, key: string) =>
  e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey && e.key.toLowerCase() === key

const isAscii = (data: string) => /^[\x00-\x7f]*$/.test(data)

async function loadFont(): Promise<void> {
  try {
    await document.fonts.load(`${FONT_SIZE}px "JetBrains Mono"`)
  } catch {
  }
}

export async function openXterm(host: HTMLElement, on: XtermEvents): Promise<Xterm> {
  const [{ Terminal }, { FitAddon }, { Unicode11Addon }, { WebLinksAddon }] = await Promise.all([
    import('@xterm/xterm'),
    import('@xterm/addon-fit'),
    import('@xterm/addon-unicode11'),
    import('@xterm/addon-web-links'),
    import('@xterm/xterm/css/xterm.css'),
    loadFont(),
  ])
  const styles = constructedStyles()
  const terminal = new Terminal({
    allowProposedApi: true,
    disableStdin: true,
    documentOverride: styles.document,
    fontFamily: getComputedStyle(document.documentElement).getPropertyValue('--font-mono'),
    fontSize: FONT_SIZE,
    linkHandler: { activate: (_, address) => openLink(address) },
    minimumContrastRatio: 4.5,
    reflowCursorLine: true,
    scrollback: SCROLLBACK,
    theme: themeOf(terminalColors()),
  })
  const fit = new FitAddon()
  terminal.loadAddon(fit)
  terminal.loadAddon(new Unicode11Addon())
  terminal.loadAddon(new WebLinksAddon((_, address) => openLink(address)))
  terminal.unicode.activeVersion = '11'
  leaveAnswersToHub(terminal)
  terminal.parser.registerOscHandler(CLIPBOARD_CODE, (data) => {
    on.programCopies(data)
    return true
  })
  terminal.attachCustomKeyEventHandler((e) => {
    // xterm.js would send ^V and stop the browser's paste event.
    if (isCtrl(e, 'v')) return false
    if (!isCtrl(e, 'c') || !terminal.hasSelection()) return true
    e.preventDefault()
    if (e.type === 'keydown') on.copyKey()
    return false
  })

  let isInWheel = false
  terminal.attachCustomWheelEventHandler(() => {
    isInWheel = true
    queueMicrotask(() => (isInWheel = false))
    return true
  })
  terminal.onData((data) => on.data(data, isInWheel))
  terminal.onBinary((data) => {
    if (isAscii(data)) on.data(data, isInWheel)
  })
  terminal.open(host)
  terminal.onSelectionChange(on.selectionMoved)
  terminal.onRender(on.selectionMoved)
  const { cellHeight, ...touch } = touchSelection(terminal)
  let unscrolled = 0

  return {
    write: (data, done) => terminal.write(data, done),
    startOver({ cols, rows }) {
      terminal.reset()
      terminal.resize(cols, rows)
    },
    measure() {
      if (host.clientWidth === 0 || host.clientHeight === 0) return null
      return fit.proposeDimensions() ?? null
    },
    linesBelow() {
      const { baseY, viewportY } = terminal.buffer.active
      return baseY - viewportY
    },
    showWithLinesBelow: (lines) => terminal.scrollToLine(terminal.buffer.active.baseY - lines),
    pixelsToCursorBottom() {
      const screen = host.querySelector('.xterm-screen')!
      return ((terminal.buffer.active.cursorY + 1) / terminal.rows) * screen.clientHeight
    },
    setColors: (colors) => (terminal.options.theme = themeOf(colors)),
    setReadOnly: (isReadOnly) => (terminal.options.disableStdin = isReadOnly),
    setFocusable: (isFocusable) => (terminal.textarea!.disabled = !isFocusable),
    hasApplicationCursorKeys: () => terminal.modes.applicationCursorKeysMode,
    hasBracketedPaste: () => terminal.modes.bracketedPasteMode,
    selection: () => terminal.getSelection(),
    clearSelection: () => terminal.clearSelection(),
    ...touch,
    scrollBy(pixels) {
      const lines = (unscrolled + pixels) / cellHeight()
      terminal.scrollLines(Math.trunc(lines))
      unscrolled = (lines % 1) * cellHeight()
    },
    afterComposition: actsAfterComposition(terminal.textarea!),
    focus: () => terminal.focus(),
    dispose() {
      terminal.dispose()
      styles.remove()
    },
  }
}
