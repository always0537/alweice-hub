// The environment variables of a machine's agents (PRD-68), as the Variables page of Settings shows
// and changes them.
import { texts } from './texts'

/** The most UTF-16 units of a name and its value together: the core refuses more. */
const MAX_LENGTH = 32_000

export const linesOf = (text: string) => text.split(/\r?\n/)

function problemOf(name: string, value: string): string | null {
  if (name === '') return texts.noVariableName
  if (/[\0\r]/.test(name) || value.includes('\0')) return texts.badVariableCharacter
  if (name.length + value.length > MAX_LENGTH) return texts.variableTooLong
  return null
}

/**
 * The variables in `text`, a `NAME=value` on each line, and the lines (from 1) that are none. The
 * core saves all it is sent or nothing, so what it would refuse is a problem here.
 */
export function readLines(text: string): {
  items: { name: string; value: string }[]
  problems: { line: number; reason: string }[]
} {
  const values = new Map<string, string>()
  const problems: { line: number; reason: string }[] = []
  linesOf(text).forEach((line, i) => {
    const start = line.trimStart()
    if (start === '' || start.startsWith('#')) return
    const at = line.indexOf('=')
    const name = line.slice(0, at).trim()
    const value = line.slice(at + 1)
    const reason = at < 0 ? texts.noEqualsSign : problemOf(name, value)
    if (reason === null) values.set(name, value)
    else problems.push({ line: i + 1, reason })
  })
  return { items: Array.from(values, ([name, value]) => ({ name, value })), problems }
}
