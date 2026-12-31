import type { Terminal } from '@xterm/xterm'

export interface SelectionBox {
  left: number
  top: number
  bottom: number
}

interface Span {
  start: number
  end: number
}

const clamp = (n: number, most: number) => Math.min(Math.max(n, 0), most)

export function touchSelection(terminal: Terminal) {
  const buffer = () => terminal.buffer.active
  const lineOf = (cell: number) => buffer().getLine(Math.floor(cell / terminal.cols))
  const widthOf = (cell: number) => lineOf(cell)?.getCell(cell % terminal.cols)?.getWidth() ?? 1
  const wholeStart = (cell: number) => (widthOf(cell) === 0 ? cell - 1 : cell)

  let word: Span = { start: 0, end: 0 }

  function grid() {
    const { left, top, width, height } = terminal.element!
      .querySelector('.xterm-screen')!
      .getBoundingClientRect()
    return { left, top, cellWidth: width / terminal.cols, cellHeight: height / terminal.rows }
  }

  function cellAt(x: number, y: number): number {
    const { left, top, cellWidth, cellHeight } = grid()
    const column = clamp(Math.floor((x - left) / cellWidth), terminal.cols - 1)
    const row = clamp(Math.floor((y - top) / cellHeight), terminal.rows - 1)
    return wholeStart((buffer().viewportY + row) * terminal.cols + column)
  }

  const charsOf = (cell: number) =>
    lineOf(cell)?.getCell(wholeStart(cell) % terminal.cols)?.getChars() ?? ''

  function isLeftEmptyByWideCharacter(cell: number): boolean {
    const next = cell + 1
    const isLastInLine = next % terminal.cols === 0
    return isLastInLine && charsOf(cell) === '' && followsOn(next) && widthOf(next) === 2
  }

  function isInWord(cell: number): boolean {
    const chars = charsOf(isLeftEmptyByWideCharacter(cell) ? cell + 1 : cell)
    return chars !== '' && !terminal.options.wordSeparator!.includes(chars)
  }

  function followsOn(cell: number): boolean {
    return cell % terminal.cols !== 0 || lineOf(cell)?.isWrapped === true
  }

  function wordAt(cell: number): Span {
    let start = cell
    let end = cell + widthOf(cell)
    if (!isInWord(cell)) return { start, end }
    while (followsOn(start) && isInWord(start - 1)) start--
    while (followsOn(end) && isInWord(end)) end++
    return { start, end }
  }

  function select({ start, end }: Span): void {
    terminal.select(start % terminal.cols, Math.floor(start / terminal.cols), end - start)
  }

  return {
    selectWordAt(x: number, y: number): void {
      word = wordAt(cellAt(x, y))
      select(word)
    },
    selectTo(x: number, y: number): void {
      const cell = cellAt(x, y)
      const end = cell + widthOf(cell)
      select({ start: Math.min(word.start, cell), end: Math.max(word.end, end) })
    },
    cellHeight: () => grid().cellHeight,
    selectionBox(): SelectionBox | null {
      const selected = terminal.getSelectionPosition()
      if (!selected || terminal.getSelection().trim() === '') return null
      const { left, top, cellWidth, cellHeight } = grid()
      const first = selected.start.y - buffer().viewportY
      const last = selected.end.y - buffer().viewportY
      if (last < 0 || first >= terminal.rows) return null
      return {
        left: left + selected.start.x * cellWidth,
        top: top + first * cellHeight,
        bottom: top + (last + 1) * cellHeight,
      }
    },
  }
}
