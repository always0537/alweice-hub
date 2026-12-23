<script lang="ts">
/** The bar the page's highlights are of, which there is one set of: closed by the next to open. */
let highlighting: { close: () => void } | null = null
</script>

<script setup lang="ts">
// Find in the conversation (PRD-11): Ctrl+F (Cmd+F on a Mac) opens this bar at the top of the
// conversation instead of the browser's own search, which cannot see folded groups. The query is
// matched against the items' text (`find.ts`), folded or not; going to a match opens its group
// (`FoldControl`) and scrolls to it. Matches are highlighted with the CSS Custom Highlight
// API (`find-all` for those on the page, `find-current` for the current one); without it there is
// only the jump and the scroll.
//
// The bar is mounted with the conversation and listens for Ctrl+F on the window while mounted, so
// without an open conversation the browser keeps the key. With several parts (PRD-42) the bar of
// the current one takes it, wherever in them the focus is, and only one bar is open at a time. It
// stays open, with its query, when the conversation is read again; another session closes it and
// clears the query.
import { computed, inject, nextTick, onBeforeUnmount, onMounted, ref, useTemplateRef, watch } from 'vue'
import type { Item } from '../../api'
import { texts } from '../../texts'
import { useInCurrentPart } from '../../workspace/partContext'
import Icon from '../ui/Icon.vue'
import { findMatches, keepCurrent, rangeOf, type Match, type MatchKey } from './find'
import { foldControlKey } from './fold'
import { todoState, todoStateKey } from './todos'

const props = defineProps<{
  /** The session shown: another one closes the bar and clears the query. */
  sessionId: string
  /** The conversation's items; `null` while it is read. */
  items: Item[] | null
  /** Whether its history cannot be read. */
  unavailable: boolean
  /** The conversation's own element: Ctrl+F in a field outside it and the parts is the browser's. */
  root: HTMLElement | null
}>()

const fold = inject(foldControlKey, null)
const todos = inject(
  todoStateKey,
  computed(() => todoState([])),
)

const shown = ref(false)
const query = ref('')
const input = useTemplateRef<HTMLInputElement>('input')
const bar = useTemplateRef<HTMLElement>('bar')

/** The items searched; `null` while the conversation is read. */
const searched = computed(() => (props.unavailable ? [] : props.items))
const matches = computed(() =>
  shown.value && searched.value ? findMatches(searched.value, todos.value.changes, query.value) : [],
)
// The current match, by its item and its number in that item, so it stays put as items arrive.
const current = ref<MatchKey | null>(null)
const position = computed(() => {
  const c = current.value
  return c === null ? -1 : matches.value.findIndex((m) => m.index === c.index && m.nth === c.nth)
})

/** What the count says: nothing for an empty query, unless there is nothing to search. */
const count = computed(() => {
  const list = searched.value
  if (list === null || list.length === 0) return texts.noResults
  if (query.value === '') return null
  if (matches.value.length === 0 || position.value < 0) return texts.noResults
  return texts.matchCount(position.value + 1, matches.value.length)
})

const keyOf = (m: Match): MatchKey => ({ index: m.index, nth: m.nth })

watch(
  [query, matches],
  ([q], [before]) => {
    if (!shown.value) return
    // A new query: the first match, gone to.
    if (q !== before) {
      const first = matches.value[0] ?? null
      current.value = first && keyOf(first)
      if (first) void jump(first)
      else paint()
      return
    }
    // Being read again: the current match is kept until the items are back.
    if (searched.value === null) return
    // New items: the same match when it is still there, without scrolling.
    const kept = keepCurrent(current.value, matches.value)
    current.value = kept && keyOf(kept)
    paint()
  },
  { flush: 'post' },
)

// Highlighting, where the browser has it.
const canHighlight = () =>
  typeof CSS !== 'undefined' && 'highlights' in CSS && typeof Highlight !== 'undefined'

/** Highlights the matches the page shows, and the current one. */
function paint() {
  if (!canHighlight() || highlighting !== me || !fold) return
  const all: Range[] = []
  let now: Range | null = null
  const elements = new Map<number, HTMLElement | null>()
  const c = current.value
  for (const m of matches.value) {
    if (!elements.has(m.index)) elements.set(m.index, fold.elementOf(m.index))
    const el = elements.get(m.index)
    const range = el ? rangeOf(el, m) : null
    if (!range) continue
    all.push(range)
    if (c !== null && m.index === c.index && m.nth === c.nth) now = range
  }
  CSS.highlights.set('find-all', new Highlight(...all))
  if (now) {
    const highlight = new Highlight(now)
    highlight.priority = 1
    CSS.highlights.set('find-current', highlight)
  } else {
    CSS.highlights.delete('find-current')
  }
}

// Going to a match: its turn and group open, then it is highlighted and scrolled to the middle.
let jumping = 0
async function jump(m: Match) {
  const mine = ++jumping
  if (!fold) return
  await fold.reveal(m.index)
  if (mine !== jumping || !shown.value) return
  const el = fold.elementOf(m.index)
  const range = el ? rangeOf(el, m) : null
  paint()
  ;(range?.startContainer.parentElement ?? el)?.scrollIntoView({ block: 'center' })
}

/** One match on (`1`) or back (`-1`), going round at either end. */
function step(by: 1 | -1) {
  const list = matches.value
  if (list.length === 0) return
  const at = position.value
  const next = at < 0 ? (by > 0 ? 0 : list.length - 1) : (at + by + list.length) % list.length
  const m = list[next]!
  current.value = keyOf(m)
  void jump(m)
}

// What the page shows changes while the bar is open (the reader opens a turn, an answer
// streams, the conversation is read again): the highlights are drawn again, once per frame.
// Highlights do not change the page, so drawing them does not set this off again.
let observer: MutationObserver | null = null
let frame: number | null = null
function watchPage() {
  if (observer || !props.root || !canHighlight()) return
  observer = new MutationObserver((records) => {
    if (records.every((r) => bar.value?.contains(r.target))) return
    if (frame !== null) return
    frame = requestAnimationFrame(() => {
      frame = null
      paint()
    })
  })
  observer.observe(props.root, { childList: true, subtree: true, characterData: true })
}
function unwatchPage() {
  observer?.disconnect()
  observer = null
  if (frame !== null) cancelAnimationFrame(frame)
  frame = null
}

async function openBar() {
  if (highlighting !== me) highlighting?.close()
  highlighting = me
  if (!shown.value) {
    shown.value = true
    watchPage()
    await nextTick()
  }
  input.value?.focus()
  input.value?.select()
}

/** Closes the bar and takes the highlights away; the query stays for next time. */
function close() {
  shown.value = false
  jumping++
  unwatchPage()
  if (highlighting !== me) return
  highlighting = null
  if (!canHighlight()) return
  CSS.highlights.delete('find-all')
  CSS.highlights.delete('find-current')
}
const me = { close }

function onInputKey(e: KeyboardEvent) {
  if (e.isComposing) return
  if (e.key === 'Enter') {
    e.preventDefault()
    step(e.shiftKey ? -1 : 1)
  } else if (e.key === 'Escape') {
    e.preventDefault()
    close()
  }
}

// Ctrl+F (Cmd+F on a Mac), taken from the browser unless the focus is in a field outside the
// parts or a dialog is open.
function isMac(): boolean {
  const nav = navigator as Navigator & { userAgentData?: { platform?: string } }
  return /mac|iphone|ipad/i.test(nav.userAgentData?.platform ?? navigator.platform)
}

/** Whether a dialog is on screen: an open <dialog>, or a dialog popover that is shown. */
function dialogShown(): boolean {
  if (document.querySelector('dialog[open]')) return true
  try {
    return document.querySelector('[role="dialog"]:popover-open') !== null
  } catch {
    // A browser that does not know :popover-open has no popover shown.
    return false
  }
}

const inCurrentPart = useInCurrentPart()

function onKey(e: KeyboardEvent) {
  if (!inCurrentPart.value) return
  if (typeof e.key !== 'string' || e.key.toLowerCase() !== 'f') return
  const mac = isMac()
  if (mac ? !e.metaKey || e.ctrlKey : !e.ctrlKey || e.metaKey) return
  if (e.altKey || e.shiftKey || e.isComposing) return
  const target = e.target
  if (
    target instanceof Element &&
    target.matches('input, textarea, [contenteditable]') &&
    !props.root?.contains(target) &&
    !target.closest('[data-part-content]')
  ) {
    return
  }
  if (dialogShown()) return
  e.preventDefault()
  void openBar()
}

onMounted(() => window.addEventListener('keydown', onKey))
onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKey)
  close()
})

// Another session: closed, and the query is gone.
watch(
  () => props.sessionId,
  () => {
    close()
    query.value = ''
    current.value = null
  },
)

const iconBtn =
  'inline-grid size-7 shrink-0 place-items-center rounded-md text-muted transition-colors duration-100 hover:bg-sunken hover:text-fg focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none'
</script>

<template>
  <div
    v-if="shown"
    ref="bar"
    class="absolute top-2 right-4 z-[6] flex max-w-[calc(100%-2rem)] items-center gap-1 rounded-lg border border-line-strong bg-surface py-1 pr-1 pl-2.5 shadow-md part-narrow:right-2"
    data-test="find-bar"
  >
    <input
      ref="input"
      v-model="query"
      type="text"
      class="h-7 w-48 min-w-0 bg-transparent text-[13px] text-fg outline-none placeholder:text-faint part-narrow:w-36"
      :placeholder="texts.find"
      :aria-label="texts.find"
      spellcheck="false"
      autocomplete="off"
      data-test="find-input"
      @keydown="onInputKey"
    />
    <span
      v-if="count !== null"
      class="shrink-0 px-1 text-[12px] whitespace-nowrap text-faint tabular-nums"
      aria-live="polite"
      data-test="find-count"
      >{{ count }}</span
    >
    <button
      type="button"
      :class="iconBtn"
      :aria-label="texts.previousMatch"
      :data-tip="texts.previousMatch"
      data-test="find-prev"
      @click="step(-1)"
    >
      <Icon name="arrowUp" :size="14" />
    </button>
    <button
      type="button"
      :class="iconBtn"
      :aria-label="texts.nextMatch"
      :data-tip="texts.nextMatch"
      data-test="find-next"
      @click="step(1)"
    >
      <Icon name="arrowDown" :size="14" />
    </button>
    <button
      type="button"
      :class="iconBtn"
      :aria-label="texts.closeSearch"
      :data-tip="texts.closeSearch"
      data-test="find-close"
      @click="close"
    >
      <Icon name="close" :size="13" />
    </button>
  </div>
</template>
