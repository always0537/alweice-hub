// A text field knows only `\n`: the file's BOM and other line endings are put back when saved.
import { Chunk } from '@codemirror/merge'
import { Text } from '@codemirror/state'
import { diffArrays } from 'diff'

const BOM = '\uFEFF'
const ENDING = /\r\n|\r|\n/g

// Without limits, two texts of ten thousand lines with nothing in common take seconds.
const CHUNK_LIMITS = { scanLimit: 500, timeout: 200 }
const LINE_LIMITS = { maxEditLength: 1000 }

export function toShown(full: string): string {
  return (full.startsWith(BOM) ? full.slice(1) : full).replace(ENDING, '\n')
}

function mostUsed(endings: readonly string[]): string {
  const counts = new Map<string, number>()
  for (const ending of endings) counts.set(ending, (counts.get(ending) ?? 0) + 1)
  let most = '\n'
  let best = 0
  for (const [ending, count] of counts) {
    if (count > best) {
      most = ending
      best = count
    }
  }
  return most
}

function unchanged(before: readonly string[], after: readonly string[]): (number | undefined)[] {
  const from: (number | undefined)[] = new Array<number | undefined>(after.length).fill(undefined)
  const a = Text.of(before)
  const b = Text.of(after)
  // Chunks start and end where a line starts, or one past the end of the text.
  const lineAt = (text: Text, pos: number) =>
    pos > text.length ? text.lines : text.lineAt(pos).number - 1
  let nextA = 0
  let nextB = 0
  const alike = (untilB: number) => {
    while (nextB < untilB) from[nextB++] = nextA++
  }
  for (const chunk of Chunk.build(a, b, CHUNK_LIMITS)) {
    alike(lineAt(b, chunk.fromB))
    nextA = lineAt(a, chunk.fromA)
    const endA = lineAt(a, chunk.toA)
    const endB = lineAt(b, chunk.toB)
    // A chunk is made from letters, and now and then takes in a line that did not change.
    const parts = diffArrays(before.slice(nextA, endA), after.slice(nextB, endB), LINE_LIMITS)
    for (const { added, removed, value } of parts ?? []) {
      if (added) nextB += value.length
      else if (removed) nextA += value.length
      else alike(nextB + value.length)
    }
    nextA = endA
    nextB = endB
  }
  alike(after.length)
  return from
}

export function toFull(full: string | null, shown: string): string {
  if (full === null || full === '') return shown
  const old = toShown(full)
  if (shown === old) return full
  const endings = full.match(ENDING) ?? []
  const lines = shown.split('\n')
  const from = unchanged(old.split('\n'), lines)
  const usual = mostUsed(endings)
  const kept = from.map((at) => (at === undefined ? undefined : endings[at]))
  const ends = kept.map((ending) => ending ?? usual)
  ends[ends.length - 1] = ''
  for (let i = 1; i < ends.length; i++) {
    // With nothing between them, `\r` and `\n` would be read as one line ending.
    if (lines[i] !== '' || ends[i - 1] !== '\r' || ends[i] !== '\n') continue
    if (kept[i] !== undefined && kept[i - 1] === undefined) ends[i - 1] = '\r\n'
    else ends[i] = '\r'
  }
  return (full.startsWith(BOM) ? BOM : '') + lines.map((line, i) => line + ends[i]).join('')
}
