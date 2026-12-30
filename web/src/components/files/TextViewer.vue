<script setup lang="ts">
// Every line goes in as text interpolation, never as HTML.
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
const ABOVE = 3
const PIECE_BYTES = 1048576

const scrollEl = useTemplateRef<HTMLDivElement>('scroll')
const scrollTop = ref(0)
const viewHeight = ref(window.innerHeight)
const target = ref<number | null>(null)
const chunkError = ref<(() => void) | null>(null)
let alive = true

const measured = new Map<number, number>()
const layoutRev = ref(0)

const shownDoc = computed(() => ({ doc: entry.text, rev: entry.textRev }))
const doc = computed(() => shownDoc.value.doc)

const count = computed(() => {
  const { doc: d } = shownDoc.value
  return d ? lineCount(d) : 0
})
const blockCount = computed(() => Math.ceil(count.value / BLOCK))
const linesIn = (b: number) => Math.min(BLOCK, count.value - b * BLOCK)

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

function lineEl(n: number): HTMLElement | null {
  return scrollEl.value?.querySelector<HTMLElement>(`[data-line="${n + 1}"]`) ?? null
}

function lineTop(n: number): number {
  if (!prefs.wrap) return n * LINE_HEIGHT
  const b = Math.floor(n / BLOCK)
  const drawn = lineEl(n)
  return (blockTops.value[b] ?? 0) + (drawn ? drawn.offsetTop : (n % BLOCK) * LINE_HEIGHT)
}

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
/** Not read as the width changes: the browser may have scrolled by itself by then. */
let place: Place | null = null
let placeFrame: number | null = null
let lastWidth = -1
let outerWidth = -1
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

function unread(encoding: string): TextDoc {
  const d = createDoc(encoding)
  d.size = Number.POSITIVE_INFINITY
  return d
}

const current = (d: TextDoc) => alive && isKept(entry) && entry.text === d

function readFailed(e: unknown, again: () => void) {
  if (e instanceof ApiError && e.code === 'FILE_NOT_FOUND') return
  chunkError.value = again
}

function readNext(): Promise<boolean> {
  const d = entry.text
  if (!d || busy || chunkError.value || d.loaded >= d.size) return Promise.resolve(false)
  if (filesSupport(props.machine) !== 'ok') return Promise.resolve(false)
  return run(async () => {
    try {
      const chunk = await readChunk(props.machine, props.path, d.loaded)
      if (!current(d)) return false
      if (d.loaded === 0 && entry.encoding === null && chunk.encoding && chunk.encoding !== d.encoding) {
        const found = createDoc(chunk.encoding)
        d.encoding = found.encoding
        d.decoder = found.decoder
      }
      if (chunk.bytes.length === 0) {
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

async function loadMore() {
  await nextTick()
  const d = entry.text
  if (!d || !alive) return
  const left = totalHeight.value - (scrollTop.value + viewHeight.value)
  if (d.loaded < d.size && left < 2 * viewHeight.value && (await readNext())) void loadMore()
}

async function readTo(n: number) {
  for (;;) {
    await idle()
    const d = entry.text
    if (!d || !alive || lineCount(d) >= n || d.loaded >= d.size || chunkError.value) return
    if (!(await readNext())) return
  }
}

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

let reloading = false
let reloadAgain = false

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

const blockObserver = new ResizeObserver((records) => {
  if (!prefs.wrap || !measureBlocks(records.map((r) => r.target))) return
  layoutRev.value++
  if (kept) keepPlace()
  else notePlace()
})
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
