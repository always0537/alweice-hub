<script setup lang="ts">
// A text file with its line numbers (PRD-37 C6). Deliberately not highlighted, code included
// (PRD-37 decision 9): every line goes in as text interpolation, never as HTML.
//
// The file is read a piece at a time from its start, and the next piece only once the reader
// scrolls near the end of what is read (decision 13: no size limit). Only the lines near what is
// on screen are drawn: lines go in blocks of BLOCK, each block as high as its lines (measured
// once drawn when lines wrap, guessed until then), placed by the sum of the heights above it.
//
// What was read lives in the tab's state (files/fileTabs.ts), so going back to the tab neither
// reads it again nor loses where it was scrolled to.
import { computed, nextTick, onBeforeUnmount, onMounted, onUpdated, ref, useTemplateRef, watch } from 'vue'
import { ApiError } from '../../api'
import { filesSupport, readChunk } from '../../files/api'
import { fileTabEntry, isKept, keepText, type ChunkResult } from '../../files/fileTabs'
import {
  appendBytes,
  createDoc,
  firstDifference,
  lineAt,
  lineCount,
  linesOf,
  sameBytes,
  type TextDoc,
} from '../../files/textDoc'
import { setWrap, useWrap } from '../../files/textPrefs'
import type { ViewerProps } from '../../files/viewers'
import { texts } from '../../texts'
import EncodingMenu from './EncodingMenu.vue'

const props = defineProps<ViewerProps>()
const entry = fileTabEntry(props.machine, props.path)
const prefs = useWrap()

const LINE_HEIGHT = 20
const BLOCK = 50
/** Lines kept above the one gone to. */
const ABOVE = 3
/** The most the core gives in one piece: a file read again is read at least this far. */
const PIECE_BYTES = 1048576

const scrollEl = useTemplateRef<HTMLDivElement>('scroll')
const scrollTop = ref(0)
const viewHeight = ref(window.innerHeight)
/** The line gone to (from 0), shown marked. */
const target = ref<number | null>(null)
/** A piece that could not be read, and how to try it again. */
const chunkError = ref<(() => void) | null>(null)
let alive = true

/** The heights measured of blocks drawn while lines wrap; bumped `layoutRev` tells it changed. */
const measured = new Map<number, number>()
const layoutRev = ref(0)

// The document is not reactive (it may hold millions of lines): `textRev` says it changed.
const shownDoc = computed(() => ({ doc: entry.text, rev: entry.textRev }))
const doc = computed(() => shownDoc.value.doc)

const count = computed(() => {
  const { doc: d } = shownDoc.value
  return d ? lineCount(d) : 0
})
const blockCount = computed(() => Math.ceil(count.value / BLOCK))
const linesIn = (b: number) => Math.min(BLOCK, count.value - b * BLOCK)

/** Where each block starts, and the end of the last one. */
const blockTops = computed(() => {
  void layoutRev.value
  const tops = new Array<number>(blockCount.value + 1)
  tops[0] = 0
  for (let b = 0; b < blockCount.value; b++) {
    const guess = linesIn(b) * LINE_HEIGHT
    tops[b + 1] = tops[b]! + (prefs.wrap ? (measured.get(b) ?? guess) : guess)
  }
  return tops
})
const totalHeight = computed(() => blockTops.value[blockCount.value] ?? 0)

/** The block at height `y` (the last one past the end). */
function blockAt(y: number): number {
  const tops = blockTops.value
  let lo = 0
  let hi = blockCount.value - 1
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1
    if (tops[mid]! <= y) lo = mid
    else hi = mid - 1
  }
  return Math.max(0, lo)
}

const shownBlocks = computed(() => {
  if (blockCount.value === 0) return []
  const from = blockAt(scrollTop.value - viewHeight.value)
  const to = blockAt(scrollTop.value + 2 * viewHeight.value)
  const out: number[] = []
  for (let b = from; b <= to; b++) out.push(b)
  return out
})

const digits = computed(() => String(Math.max(1, count.value)).length)
const minWidth = computed(() =>
  prefs.wrap ? undefined : `calc(${(shownDoc.value.doc?.maxCols ?? 0) + digits.value}ch + 2.5rem)`,
)

/** The element of line `n` (from 0) when it is drawn. */
function lineEl(n: number): HTMLElement | null {
  return scrollEl.value?.querySelector<HTMLElement>(`[data-line="${n + 1}"]`) ?? null
}

/** How far down line `n` (from 0) starts. */
function lineTop(n: number): number {
  if (!prefs.wrap) return n * LINE_HEIGHT
  const b = Math.floor(n / BLOCK)
  const drawn = lineEl(n)
  return (blockTops.value[b] ?? 0) + (drawn ? drawn.offsetTop : (n % BLOCK) * LINE_HEIGHT)
}

/** The line at height `y` (from 0), and how far into it `y` is. */
function lineAtHeight(y: number): { line: number; offset: number } {
  const last = Math.max(0, count.value - 1)
  if (!prefs.wrap) {
    const line = Math.min(last, Math.max(0, Math.floor(y / LINE_HEIGHT)))
    return { line, offset: Math.max(0, y - line * LINE_HEIGHT) }
  }
  const b = blockAt(y)
  let line = b * BLOCK
  const end = Math.min(count.value, line + BLOCK)
  for (let n = line + 1; n < end; n++) {
    if (lineTop(n) > y) break
    line = n
  }
  return { line, offset: Math.max(0, y - lineTop(line)) }
}

function measure() {
  viewHeight.value = scrollEl.value?.clientHeight || window.innerHeight
}

function setScroll(y: number) {
  const el = scrollEl.value
  if (!el) return
  kept = null
  el.scrollTop = y
  scrollTop.value = el.scrollTop
}

type Place = { line: number; offset: number }
/**
 * The top line as the last scroll left it, for when the width changes with lines that wrap. Not
 * read as that is heard of: the browser may have scrolled by itself by then.
 */
let place: Place | null = null
let placeFrame: number | null = null
let lastWidth = -1
/** With the scrollbar: one that comes with the content wraps the lines anew, but keeps no place. */
let outerWidth = -1
/**
 * The place kept to since the width changed, until the reader scrolls: the blocks above it are
 * only as high as they are guessed to be until each is drawn. `top`: where it was last scrolled to.
 */
let kept: { place: Place; top: number } | null = null

function keepPlace() {
  void nextTick(() => {
    if (!alive || !kept) return
    const { place } = kept
    setScroll(lineTop(place.line) + place.offset)
    kept = { place, top: scrollTop.value }
  })
}

function notePlace() {
  placeFrame ??= requestAnimationFrame(() => {
    placeFrame = null
    const el = scrollEl.value
    if (alive && el && !kept && el.offsetWidth === outerWidth) place = lineAtHeight(el.scrollTop)
  })
}

function onScroll() {
  scrollTop.value = scrollEl.value?.scrollTop ?? 0
  void loadMore()
  if (!prefs.wrap || scrollEl.value?.offsetWidth !== outerWidth) return
  if (kept?.top === scrollTop.value) return
  kept = null
  notePlace()
}

// --- Reading ---

/** The read on the way, so that only one is. */
let busy: Promise<unknown> | null = null

function run<T>(task: () => Promise<T>): Promise<T> {
  const p = task().finally(() => {
    if (busy === p) busy = null
  })
  busy = p
  return p
}

async function idle() {
  while (busy) await busy.catch(() => {})
}

/** A document with nothing read yet: its size is not known until the first piece comes. */
function unread(encoding: string): TextDoc {
  const d = createDoc(encoding)
  d.size = Number.POSITIVE_INFINITY
  return d
}

const current = (d: TextDoc) => alive && isKept(entry) && entry.text === d

/** What reading a piece failing shows: nothing for a file gone (the tab says so). */
function readFailed(e: unknown, again: () => void) {
  if (e instanceof ApiError && e.code === 'FILE_NOT_FOUND') return
  chunkError.value = again
}

/** Reads the next piece of the document; whether it could. */
function readNext(): Promise<boolean> {
  const d = entry.text
  if (!d || busy || chunkError.value || d.loaded >= d.size) return Promise.resolve(false)
  if (filesSupport(props.machine) !== 'ok') return Promise.resolve(false)
  return run(async () => {
    try {
      const chunk = await readChunk(props.machine, props.path, d.loaded)
      if (!current(d)) return false
      // Markdown and html shown as text start without the tab's first piece: the encoding the
      // core found comes with this one.
      if (d.loaded === 0 && entry.encoding === null && chunk.encoding && chunk.encoding !== d.encoding) {
        const found = createDoc(chunk.encoding)
        d.encoding = found.encoding
        d.decoder = found.decoder
      }
      if (chunk.bytes.length === 0) {
        // Shorter than it was: nothing more to read until it changes.
        d.size = d.loaded
      } else {
        appendBytes(d, chunk.bytes, chunk.size, chunk.mtime)
      }
      entry.textRev++
      return true
    } catch (e) {
      if (current(d)) readFailed(e, retryNext)
      return false
    }
  })
}

function retryNext() {
  chunkError.value = null
  void readNext().then(() => loadMore())
}

/** Reads on while the end of what is read is within two screens of what is shown. */
async function loadMore() {
  await nextTick()
  const d = entry.text
  if (!d || !alive) return
  const left = totalHeight.value - (scrollTop.value + viewHeight.value)
  if (d.loaded < d.size && left < 2 * viewHeight.value && (await readNext())) void loadMore()
}

/** Reads on until line `n` (from 1) is read, or the whole file. */
async function readTo(n: number) {
  for (;;) {
    await idle()
    const d = entry.text
    if (!d || !alive || lineCount(d) >= n || d.loaded >= d.size || chunkError.value) return
    if (!(await readNext())) return
  }
}

/** Shows line `n` (from 1) marked, with a few lines above it; the end when there is none. */
async function goToLine(n: number) {
  entry.lineShown = n
  await readTo(n)
  if (!alive || !entry.text) return
  await nextTick()
  if (n <= count.value) {
    target.value = n - 1
    setScroll(lineTop(Math.max(0, n - 1 - ABOVE)))
  } else {
    target.value = null
    setScroll(Math.max(0, totalHeight.value - viewHeight.value))
  }
  void loadMore()
}

/** Reads the file again in `encoding`, from the top. */
function reopenWith(encoding: string) {
  entry.encoding = encoding
  void (async () => {
    await idle()
    if (!alive) return
    chunkError.value = null
    target.value = null
    entry.scroll = null
    entry.textVersion = entry.version
    keepText(entry, unread(encoding))
    await nextTick()
    setScroll(0)
    await readNext()
    void loadMore()
  })()
}

// --- The file changed ---

let reloading = false
let reloadAgain = false

/** Reads the file again, once at a time: a change meanwhile reads it once more after. */
async function reload() {
  if (reloading) {
    reloadAgain = true
    return
  }
  reloading = true
  try {
    do {
      reloadAgain = false
      await idle()
      if (!alive) return
      const version = entry.version
      if (await run(reloadOnce)) entry.textVersion = version
    } while (reloadAgain && alive)
  } finally {
    reloading = false
  }
  void loadMore()
}

function retryReload() {
  chunkError.value = null
  void reload()
}

/**
 * The file changed. When it only grew (the last bytes read are still there, followed by more),
 * only what is new is added, and nothing moves. Otherwise it is read again from its start as far
 * as it was read, the old lines shown meanwhile, and the new ones put in their place: the screen
 * stays when every change is below it; else the line at its top stays at the top, or the end
 * shows when the file is now shorter than that (PRD-37 decision 45).
 */
async function reloadOnce(): Promise<boolean> {
  const old = entry.text
  if (!old) return false
  let tailPiece: ChunkResult
  try {
    tailPiece = await readChunk(props.machine, props.path, old.tailStart)
  } catch (e) {
    if (current(old)) readFailed(e, retryReload)
    return false
  }
  if (!current(old)) return false
  const kept = old.tail.length
  if (
    tailPiece.size > old.size &&
    tailPiece.bytes.length >= kept &&
    sameBytes(tailPiece.bytes.subarray(0, kept), old.tail)
  ) {
    appendBytes(old, tailPiece.bytes.subarray(kept), tailPiece.size, tailPiece.mtime)
    chunkError.value = null
    entry.textRev++
    return true
  }
  const target = Math.min(tailPiece.size, Math.max(old.loaded, PIECE_BYTES))
  const next = createDoc(old.encoding)
  // Read from the start already: no need to ask for it twice.
  let chunk: ChunkResult | null = old.tailStart === 0 ? tailPiece : null
  try {
    for (;;) {
      chunk ??= await readChunk(props.machine, props.path, next.loaded)
      if (!current(old)) return false
      if (chunk.bytes.length === 0) {
        next.size = next.loaded
        break
      }
      appendBytes(next, chunk.bytes, chunk.size, chunk.mtime)
      chunk = null
      if (next.loaded >= Math.min(target, next.size)) break
    }
  } catch (e) {
    if (current(old)) readFailed(e, retryReload)
    return false
  }
  const y = scrollEl.value?.scrollTop ?? scrollTop.value
  const top = lineAtHeight(y)
  const last = lineAtHeight(y + viewHeight.value).line
  const changedAt = firstDifference(linesOf(old), linesOf(next))
  chunkError.value = null
  keepText(entry, next)
  measured.clear()
  layoutRev.value++
  await nextTick()
  if (changedAt > last) setScroll(y)
  else if (top.line < lineCount(next)) setScroll(lineTop(top.line) + top.offset)
  else setScroll(Math.max(0, totalHeight.value - viewHeight.value))
  return true
}

// --- Mounting ---

function start() {
  if (entry.text) return
  const first = entry.first
  const d = unread(entry.encoding ?? first?.encoding ?? 'utf-8')
  if (first) {
    appendBytes(d, first.bytes, first.size, first.mtime)
    entry.first = null
  }
  entry.textVersion = entry.version
  keepText(entry, d)
}
start()
// Changed while another tab was shown, before its reload was done.
if (entry.textVersion !== entry.version) void reload()

watch(
  () => props.version,
  () => void reload(),
)
watch(
  () => props.line,
  (n) => {
    if (n !== undefined) void goToLine(n)
  },
)
watch(
  () => prefs.wrap,
  () => {
    measured.clear()
    layoutRev.value++
    place = kept = null
  },
)
watch(
  () => filesSupport(props.machine),
  (s) => {
    if (s === 'ok') void loadMore()
  },
)

// Lines that wrap: each block drawn is measured, and measured again when the width changes.
const blockObserver = new ResizeObserver((records) => {
  if (!prefs.wrap || !measureBlocks(records.map((r) => r.target))) return
  layoutRev.value++
  // Other lines are at the top now, without a scroll event, unless they are kept there.
  if (kept) keepPlace()
  else notePlace()
})
/** Whether any of the blocks is not as high as it was known to be. */
function measureBlocks(blocks: Iterable<Element>): boolean {
  let changed = false
  for (const el of blocks) {
    const b = Number((el as HTMLElement).dataset.block)
    const h = (el as HTMLElement).offsetHeight
    if (measured.get(b) === h) continue
    measured.set(b, h)
    changed = true
  }
  return changed
}
const viewObserver = new ResizeObserver(() => {
  measure()
  const width = scrollEl.value?.clientWidth ?? 0
  const outer = scrollEl.value?.offsetWidth ?? 0
  const resized = outer !== outerWidth
  outerWidth = outer
  if (width !== lastWidth) {
    lastWidth = width
    if (prefs.wrap && measured.size > 0) {
      measured.clear()
      // Those drawn may have told their new height already, before this was heard of.
      measureBlocks(observed)
      layoutRev.value++
      if (resized && kept === null && place) kept = { place, top: -1 }
      if (kept) keepPlace()
      else notePlace()
    }
  }
  void loadMore()
})
const observed = new Set<Element>()

function observeBlocks() {
  const now = new Set(scrollEl.value?.querySelectorAll('[data-block]') ?? [])
  for (const el of observed) {
    if (!now.has(el)) {
      blockObserver.unobserve(el)
      observed.delete(el)
    }
  }
  for (const el of now) {
    if (!observed.has(el)) {
      blockObserver.observe(el)
      observed.add(el)
    }
  }
}

onMounted(async () => {
  measure()
  if (scrollEl.value) viewObserver.observe(scrollEl.value)
  window.addEventListener('resize', measure)
  observeBlocks()
  if (props.line !== undefined && (entry.lineShown !== props.line || entry.scroll === null)) {
    await goToLine(props.line)
    return
  }
  const saved = entry.scroll
  if (saved) {
    // The editor may have been there, with nothing of the file read in here yet.
    await readTo(saved.line + 1)
    await nextTick()
    if (!alive) return
    setScroll(lineTop(saved.line) + saved.offset)
  }
  void loadMore()
})
onUpdated(observeBlocks)

onBeforeUnmount(() => {
  if (entry.text) entry.scroll = lineAtHeight(scrollEl.value?.scrollTop ?? scrollTop.value)
  alive = false
  if (placeFrame !== null) cancelAnimationFrame(placeFrame)
  window.removeEventListener('resize', measure)
  blockObserver.disconnect()
  viewObserver.disconnect()
})

function toggleWrap() {
  setWrap(!prefs.wrap)
}
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col" data-test="text-viewer">
    <div class="flex h-8 shrink-0 items-center justify-end gap-1.5 border-b border-line px-2">
      <EncodingMenu v-if="doc" :encoding="doc.encoding" @pick="reopenWith" />
      <button
        type="button"
        class="inline-flex h-6 shrink-0 items-center rounded-md px-1.5 text-[12px] transition-colors duration-100 hover:bg-sunken hover:text-fg"
        :class="prefs.wrap ? 'bg-sunken text-fg' : 'text-muted'"
        :aria-pressed="prefs.wrap"
        data-test="wrap-lines"
        @click="toggleWrap"
      >
        {{ texts.wrapLines }}
      </button>
    </div>
    <div
      ref="scroll"
      class="min-h-0 flex-1 overflow-auto font-mono text-[12.5px] leading-5 text-fg"
      :class="prefs.wrap ? 'whitespace-pre-wrap break-words' : 'whitespace-pre'"
      style="tab-size: 4"
      data-test="text-scroll"
      @scroll="onScroll"
    >
      <div class="relative" :style="{ height: `${totalHeight}px`, minWidth }">
        <div
          v-for="b in shownBlocks"
          :key="b"
          class="absolute inset-x-0"
          :style="{ top: `${blockTops[b]}px` }"
          :data-block="b"
        >
          <div
            v-for="i in linesIn(b)"
            :key="i"
            class="relative flex"
            :data-line="b * BLOCK + i"
            data-test="text-line"
          >
            <span
              v-if="target === b * BLOCK + i - 1"
              class="pointer-events-none absolute inset-0 bg-accent-tint"
              aria-hidden="true"
              data-test="line-target"
            />
            <span
              class="relative shrink-0 pr-4 pl-2 text-right text-faint select-none"
              :style="{ minWidth: `calc(${digits}ch + 1.5rem)` }"
              data-test="line-number"
              >{{ b * BLOCK + i }}</span
            ><span class="relative min-w-0 flex-1" data-test="text-code">{{ shownDoc.doc ? lineAt(shownDoc.doc, b * BLOCK + i - 1) : '' }}</span>
          </div>
        </div>
      </div>
      <div
        v-if="chunkError"
        class="sticky left-0 flex items-center gap-3 px-4 py-2 font-sans text-[13px] whitespace-normal text-muted"
        data-test="chunk-error"
      >
        <span>{{ texts.fileUnreadable }}</span>
        <button
          type="button"
          class="rounded-md border border-line px-2 py-0.5 text-fg hover:bg-surface-hover"
          @click="chunkError()"
        >
          {{ texts.retry }}
        </button>
      </div>
    </div>
  </div>
</template>
