// A conversation's items laid out as turns and groups, and the diff rows behind the files a turn
// changed; plain functions, no component mounted.
import { describe, expect, it } from 'vitest'
import type { ToolDiff } from '../src/api'
import { diffRows } from '../src/components/conversation/tools'

describe('diffRows', () => {
  it('diffRows caches by diff object', () => {
    const diff: ToolDiff = { path: 'a.rs', oldText: 'a\nb\n', newText: 'a\nc\n' }
    const first = diffRows(diff)
    expect(diffRows(diff)).toBe(first)
    expect(first).toEqual([
      { line: 'a', kind: 'ctx' },
      { line: 'b', kind: 'del' },
      { line: 'c', kind: 'add' },
    ])
    const same = { ...diff }
    expect(diffRows(same)).not.toBe(first)
    expect(diffRows(same)).toEqual(first)
    const created: ToolDiff = { path: 'b.rs', oldText: null, newText: 'x\ny\n' }
    expect(diffRows(created)).toEqual([
      { line: 'x', kind: 'add' },
      { line: 'y', kind: 'add' },
    ])
    expect(diffRows(created)).toBe(diffRows(created))
  })
})

