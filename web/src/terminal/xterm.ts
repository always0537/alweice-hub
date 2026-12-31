import type { ITheme } from '@xterm/xterm'
import { type TerminalColors, terminalColors } from './colors'
import { answerNothing } from './quiet'
import { constructedStyles } from './styles'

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
  hasApplicationCursorKeys(): boolean
  focus(): void
  dispose(): void
}

export interface XtermEvents {
  data(data: string, isFromWheel: boolean): void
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

const isAscii = (data: string) => /^[\x00-\x7f]*$/.test(data)

async function loadFont(): Promise<void> {
  try {
    await document.fonts.load(`${FONT_SIZE}px "JetBrains Mono"`)
  } catch {
  }
}

export async function openXterm(host: HTMLElement, on: XtermEvents): Promise<Xterm> {
  const [{ Terminal }, { FitAddon }, { Unicode11Addon }] = await Promise.all([
    import('@xterm/xterm'),
    import('@xterm/addon-fit'),
    import('@xterm/addon-unicode11'),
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
    minimumContrastRatio: 4.5,
    reflowCursorLine: true,
    scrollback: SCROLLBACK,
    theme: themeOf(terminalColors()),
  })
  const fit = new FitAddon()
  terminal.loadAddon(fit)
  terminal.loadAddon(new Unicode11Addon())
  terminal.unicode.activeVersion = '11'
  answerNothing(terminal)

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
    hasApplicationCursorKeys: () => terminal.modes.applicationCursorKeysMode,
    focus: () => terminal.focus(),
    dispose() {
      terminal.dispose()
      styles.remove()
    },
  }
}
