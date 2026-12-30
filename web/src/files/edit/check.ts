import type { Text } from '@codemirror/state'

export interface Check {
  length: number
  sum: number
}

export function checkOf(parts: Iterable<string>): Check {
  let length = 0
  let sum = 2166136261
  for (const part of parts) {
    length += part.length
    for (let i = 0; i < part.length; i++) sum = Math.imul(sum ^ part.charCodeAt(i), 16777619)
  }
  return { length, sum: sum >>> 0 }
}

export const checkOfDoc = (doc: Text): Check => checkOf(doc.iter())
