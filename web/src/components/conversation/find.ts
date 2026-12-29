// Search in a conversation: the text of each item that search looks at, and where a query
// matches it. The text comes from the items, not the page, so folded groups count too.
//
// What is searched: the names of the files in a user message, not their paths, and its text;
// an answer's text as the page shows it (rendered by the
// same `md`, without the code blocks' heads); a tool's target, or its title when it has no kind;
// a to-do call's change row instead, when there is one; an answered request's title and label
// (a cancelled one: nothing); a notice's text; not the agent's thinking (PRD-12 decision 8), nor
// its Thinking label. Each of those is one segment, in the order the item shows them; on the
// page each is an element marked `data-find`. A match never spans segments or items, and its
// place is counted in the original string.
import type { Item } from '../../api'
import { md } from '../../markdown'
import { fileNameOf, splitFiles } from '../../messageFiles'
import { todoChangeText, type TodoChange } from './todos'

/** One place a query matches. */
export interface Match {
  /** The item's position in the items. */
  index: number
  /** Which of the item's segments. */
  segment: number
  /** Where in the segment, as offsets into the original string. */
  start: number
  end: number
  /** Its number within the item (0 is the first), by segment and then by place. */
  nth: number
}

/** A match as it is remembered across new matches: its item and its number in that item. */
export type MatchKey = Pick<Match, 'index' | 'nth'>

/** The text a rendered answer shows: the HTML parsed (never attached or run), code heads left out. */
export function markdownText(text: string): string {
  const template = document.createElement('template')
  template.innerHTML = md.render(text)
  for (const head of template.content.querySelectorAll('.code-head')) head.remove()
  return template.content.textContent ?? ''
}

// Answers are the only text that costs anything to work out, so theirs is kept per item, until
// its text changes (an answer still coming).
const answers = new WeakMap<object, { text: string; result: string }>()

function answerText(item: object, text: string): string {
  const kept = answers.get(item)
  if (kept && kept.text === text) return kept.result
  const result = markdownText(text)
  answers.set(item, { text, result })
  return result
}

/**
 * The segments of `item` that search looks at, in the order the page shows them. `change` is what
 * the item changed in the to-do list, when it is a to-do call the conversation knows a change of.
 */
export function segmentsOf(item: Item, change: TodoChange | null): string[] {
  switch (item.type) {
    case 'user': {
      if (item.mail) return [item.text]
      const { typed, paths } = splitFiles(item.text)
      return [...paths.map(fileNameOf), typed]
    }
    case 'assistant':
      return [answerText(item, item.text)]
    case 'tool': {
      const kind = item.kind ?? null
      if (kind === null) return [item.title]
      if (kind === 'todos' && change !== null) return [todoChangeText(change)]
      return item.target ? [item.target] : []
    }
    case 'request':
      return item.label === null ? [] : [item.title, item.label]
    case 'notice':
      return [item.text]
    case 'thinking':
      return []
    // A fixed text is not searched (PRD-21 decision 21); the instructions are in the message.
    case 'compaction':
      return []
  }
}

/** `s` as a pattern that matches itself (with the `u` flag, which allows only these escapes). */
export function escapeForRegExp(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&')
}

/**
 * Every place `query` matches in `items`, ignoring case and taken literally, ordered by item, then
 * segment, then place. `changes` are the to-do changes by item position. An empty query matches
 * nothing.
 */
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
      // A new RegExp each time: a `g` one carries its lastIndex along.
      for (const m of text.matchAll(new RegExp(source, 'giu'))) {
        found.push({ index, segment, start: m.index, end: m.index + m[0].length, nth: nth++ })
      }
    })
  })
  return found
}

const before = (a: MatchKey, b: MatchKey) => a.index < b.index || (a.index === b.index && a.nth < b.nth)

/**
 * Which match is current once the matches were worked out again: the same one (same item, same
 * number in it) when it is still there; otherwise the first one after where it was, or the first
 * of all; none when nothing matches.
 */
export function keepCurrent(old: MatchKey | null, matches: readonly Match[]): Match | null {
  if (matches.length === 0) return null
  if (old === null) return matches[0]!
  const same = matches.find((m) => m.index === old.index && m.nth === old.nth)
  if (same) return same
  return matches.find((m) => before(old, m)) ?? matches[0]!
}

// On the page: an item's segments are the elements marked `data-find` inside the item's element,
// in order, and a segment's text is its text nodes, without those in a code block's head. This is
// the same text `segmentsOf` gives, so a match's offsets point into it.

/** The elements of an item's segments, in the order the page shows them. */
export function segmentElements(item: Element): Element[] {
  return [...item.querySelectorAll('[data-find]')]
}

/** The text nodes of a segment, in order, without those in a code block's head. */
export function segmentTextNodes(segment: Element): Text[] {
  const nodes: Text[] = []
  const walker = document.createTreeWalker(segment, NodeFilter.SHOW_TEXT)
  for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
    if (!node.parentElement?.closest('.code-head')) nodes.push(node as Text)
  }
  return nodes
}

/**
 * The range of `match` within the element of its item; `null` when the page does not show that
 * text (the segment or the offsets are not there).
 */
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
