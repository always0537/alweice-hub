import { expect, it } from 'vitest'
import type { RequestKind } from '../src/api'
import { asked } from '../src/asked'

const TWO_LINES = 'Pick one.\nIt can change later.'

it.each<[RequestKind, string, string[], string]>([
  ['question', 'AskUserQuestion', ['Which color?'], 'Which color?'],
  [
    'question',
    'AskUserQuestion',
    ['Which color?', 'What size?'],
    '1. Which color?\n2. What size?',
  ],
  ['question', 'Color', [TWO_LINES], TWO_LINES],
  ['question', 'Pick', [], 'Pick'],
  ['question', 'Pick', [''], 'Pick'],
  ['question', 'Pick', ['', 'What size?'], '1. \n2. What size?'],
  ['permission', 'Run ls', [], 'Run ls'],
  ['plan', 'Plan', [], 'Plan'],
])('what was asked: %s %s %j', (kind, title, texts, want) => {
  const questions = texts.map((text, i) => ({ id: `${i}`, text, options: [], multi: false }))
  expect(asked({ requestId: 'q1', kind, title, body: null, options: [], questions })).toBe(want)
})
