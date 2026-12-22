// What a save tells the core its result must be (PRD-40): how many UTF-16 code units the text has
// and their 32-bit FNV-1a, one step for each whole unit. The core counts the same
// (`crates/hub-core/src/files/edit/save.rs`); both test the same table of values.
import type { Text } from '@codemirror/state'

export interface Check {
  length: number
  sum: number
}

/** The check of the text `parts` make together. */
export function checkOf(parts: Iterable<string>): Check {
  let length = 0
  let sum = 2166136261
  for (const part of parts) {
    length += part.length
    for (let i = 0; i < part.length; i++) sum = Math.imul(sum ^ part.charCodeAt(i), 16777619)
  }
  return { length, sum: sum >>> 0 }
}

/** The check of a whole document, without joining it into one string (it may have 10 MB). */
export const checkOfDoc = (doc: Text): Check => checkOf(doc.iter())
