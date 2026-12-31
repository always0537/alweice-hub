import type { Item } from '../../api'
import { shownText } from '../../mail'
import { md } from '../../markdown'
import { fileNameOf, splitFiles } from '../../messageFiles'
import { leadDecision } from './decision'
import { mailSegments } from './mail'
import { toolTarget } from './team'
import { todoChangeText, type TodoChange } from './todos'

export interface Match {
  index: number
  segment: number
  start: number
  end: number
  nth: number
}

export type MatchKey = Pick<Match, 'index' | 'nth'>

/** The HTML is only parsed, never attached or run. */
export function markdownText(text: string): string {
  const template = document.createElement('template')
  template.innerHTML = md.render(text)
  for (const head of template.content.querySelectorAll('.code-head')) head.remove()
  return template.content.textContent ?? ''
}

const answers = new WeakMap<object, { text: string; result: string }>()

function answerText(item: object, text: string): string {
  const kept = answers.get(item)
  if (kept && kept.text === text) return kept.result
  const result = markdownText(text)
  answers.set(item, { text, result })
  return result
}

export function segmentsOf(item: Item, change: TodoChange | null): string[] {
  switch (item.type) {
    case 'user': {
      const notes = (item.notes ?? []).flatMap((note) => mailSegments(note, note.text))
      if (item.mail) return [...notes, ...mailSegments(item.mail, shownText(item))]
      const { typed, paths } = splitFiles(item.text)
      return [...notes, ...paths.map(fileNameOf), typed]
    }
    case 'assistant':
      return [answerText(item, item.text)]
    case 'tool': {
      const kind = item.kind ?? null
      if (kind === null) return [item.title]
      if (kind === 'todos' && change !== null) return [todoChangeText(change)]
      const target = toolTarget(item)
      return target ? [target] : []
    }
    case 'request': {
      const decision = leadDecision(item)
      if (decision) return [decision.text, ...(decision.about === null ? [] : [decision.about])]
      return item.label === null ? [] : [item.title, item.label]
    }
    case 'notice':
      return [item.text]
    case 'thinking':
      return []
    case 'compaction':
      return []
  }
}

/** With the `u` flag only these characters may be escaped. */
export function escapeForRegExp(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&')
}

export function findMatches(
  items: readonly Item[],
  changes: ReadonlyMap<number, TodoChange>,
  query: string,
): Match[] {
  if (query === '') return []
  const source = escapeForRegExp(query)
  const found: Match[] = []
  items.forEach((item, index) => {
    let nth = 0
    segmentsOf(item, changes.get(index) ?? null).forEach((text, segment) => {
      for (const m of text.matchAll(new RegExp(source, 'giu'))) {
        found.push({ index, segment, start: m.index, end: m.index + m[0].length, nth: nth++ })
      }
    })
  })
  return found
}

const before = (a: MatchKey, b: MatchKey) => a.index < b.index || (a.index === b.index && a.nth < b.nth)

export function keepCurrent(old: MatchKey | null, matches: readonly Match[]): Match | null {
  if (matches.length === 0) return null
  if (old === null) return matches[0]!
  const same = matches.find((m) => m.index === old.index && m.nth === old.nth)
  if (same) return same
  return matches.find((m) => before(old, m)) ?? matches[0]!
}

export function segmentElements(item: Element): Element[] {
  return [...item.querySelectorAll('[data-find]')]
}

export function segmentTextNodes(segment: Element): Text[] {
  const nodes: Text[] = []
  const walker = document.createTreeWalker(segment, NodeFilter.SHOW_TEXT)
  for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
    if (!node.parentElement?.closest('.code-head')) nodes.push(node as Text)
  }
  return nodes
}

export function rangeOf(item: Element, match: Match): Range | null {
  const segment = segmentElements(item)[match.segment]
  if (!segment) return null
  let startNode: Text | null = null
  let startOffset = 0
  let seen = 0
  for (const node of segmentTextNodes(segment)) {
    const length = node.data.length
    if (startNode === null && match.start < seen + length) {
      startNode = node
      startOffset = match.start - seen
    }
    if (startNode !== null && match.end <= seen + length) {
      const range = document.createRange()
      range.setStart(startNode, startOffset)
      range.setEnd(node, match.end - seen)
      return range
    }
    seen += length
  }
  return null
}
