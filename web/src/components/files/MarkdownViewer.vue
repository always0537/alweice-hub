<script setup lang="ts">
// A Markdown file laid out the way GitHub shows it (PRD-37 C9), rendered and sanitized by
// files/markdownFile.ts. What was read lives in the tab's state (files/fileTabs.ts), so going back
// to the tab neither reads it again nor loses where it was scrolled to.
//
// Deliberately not done:
// - The whole file is read before anything shows, whatever its size: laying it out needs all of
//   its text (a list or a table may go on to its last line).
// - No Copy button on code blocks and no check boxes in task lists: the allow list keeps neither
//   `button` nor `input`, because the file's content is not trusted.
// - No encoding menu: the file is read in the encoding the core found; the text viewer is where
//   another one can be picked.
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useTemplateRef, watch } from 'vue'
import { ApiError } from '../../api'
import { readChunk, statPaths } from '../../files/api'
import { fileTabEntry, isKept, keepText } from '../../files/fileTabs'
import {
  classifyLink,
  renderMarkdownFile,
  scrollAfterChange,
  topAnchor,
  visibleEndLine,
  type BlockBox,
  type MdContext,
} from '../../files/markdownFile'
import { openFolderLink } from '../../files/extraPanes'
import { closeTransfers } from '../../files/transfersView'
import { parentOf } from '../../files/path'
import {
  appendBytes,
  createDoc,
  firstDifference,
  lineCount,
  linesOf,
  type TextDoc,
} from '../../files/textDoc'
import type { ViewerProps } from '../../files/viewers'
import { texts } from '../../texts'
import { openFile } from '../../workspace/tabs'
import Btn from '../ui/Btn.vue'

const props = defineProps<ViewerProps>()
const entry = fileTabEntry(props.machine, props.path)

/** What is left above a line gone to. */
const ABOVE_LINE = 60
const MARK = 'bg-accent-tint'

const scrollEl = useTemplateRef<HTMLDivElement>('scroll')
const bodyEl = useTemplateRef<HTMLDivElement>('body')
/** The first read failed: "Cannot read this file." and Retry. */
const failed = ref(false)
let alive = true

const ctx = computed<MdContext>(() => ({
  machine: props.machine,
  dir: parentOf(props.machine, props.path) ?? props.path,
}))

const html = computed(() => {
  void entry.textRev
  const doc = entry.text
  return doc ? renderMarkdownFile(linesOf(doc).join('\n'), ctx.value) : null
})

/** Every element that knows the line it starts at, in the order of the file. */
function boxes(): BlockBox[] {
  const scroller = scrollEl.value
  const body = bodyEl.value
  if (!scroller || !body) return []
  const base = scroller.getBoundingClientRect().top - scroller.scrollTop
  return [...body.querySelectorAll<HTMLElement>('[data-source-line]')].map((el) => {
    const r = el.getBoundingClientRect()
    return { line: Number(el.dataset.sourceLine), top: r.top - base, bottom: r.bottom - base }
  })
}

/** The last element starting at or above `line` (from 1), and where it is. */
function elementAt(line: number): { el: HTMLElement; top: number } | null {
  const els = [...(bodyEl.value?.querySelectorAll<HTMLElement>('[data-source-line]') ?? [])]
  const all = boxes()
  let found: { el: HTMLElement; top: number } | null = null
  for (let i = 0; i < all.length; i++) {
    if (all[i]!.line <= line) found = { el: els[i]!, top: all[i]!.top }
  }
  return found
}

function setScroll(y: number) {
  if (scrollEl.value) scrollEl.value.scrollTop = Math.max(0, y)
}

function toEnd() {
  const s = scrollEl.value
  if (s) s.scrollTop = Math.max(0, s.scrollHeight - s.clientHeight)
}

function saveScroll() {
  const s = scrollEl.value
  if (s && entry.text) entry.scroll = topAnchor(boxes(), s.scrollTop)
}

let frame: number | null = null
function onScroll() {
  if (frame !== null) return
  frame = requestAnimationFrame(() => {
    frame = null
    if (alive) saveScroll()
  })
}

// --- The line gone to ---

/** Marks the element holding line `props.line`; with `go`, scrolls to it too. */
function markLine(go: boolean) {
  const body = bodyEl.value
  if (!body) return
  for (const el of body.querySelectorAll('[data-line-target]')) {
    el.removeAttribute('data-line-target')
    el.classList.remove(MARK)
  }
  const n = props.line
  const doc = entry.text
  if (n === undefined || !doc) return
  if (go) entry.lineShown = n
  if (n > lineCount(doc)) {
    if (go) toEnd()
    return
  }
  const at = elementAt(n)
  if (!at) return
  at.el.setAttribute('data-line-target', '')
  at.el.classList.add(MARK)
  if (go) setScroll(at.top - ABOVE_LINE)
}

// --- Reading ---

/** The number of the latest read; an answer to any other one is dropped. */
let seq = 0
const live = (n: number) => alive && n === seq && isKept(entry)

/** The whole file, piece by piece; `null` once the read is no longer wanted. */
async function readAll(n: number): Promise<TextDoc | null> {
  const first = await readChunk(props.machine, props.path, 0)
  if (!live(n)) return null
  const doc = createDoc(first.encoding ?? 'utf-8')
  appendBytes(doc, first.bytes, first.size, first.mtime)
  while (doc.loaded < doc.size) {
    const chunk = await readChunk(props.machine, props.path, doc.loaded)
    if (!live(n)) return null
    if (chunk.bytes.length === 0) break
    appendBytes(doc, chunk.bytes, chunk.size, chunk.mtime)
  }
  return doc
}

/**
 * Reads the file and shows it in place of what was shown. The first time, a failure says so; once
 * something is shown, it stays (the tab tells when the file is gone or the machine offline), and
 * the view is kept in place by the rules of files/markdownFile.ts.
 */
async function readOnce() {
  const n = ++seq
  const version = props.version
  const old = entry.text
  let doc: TextDoc | null
  try {
    doc = await readAll(n)
  } catch (e) {
    if (!live(n) || entry.text) return
    // A file gone: the tab says so, and reads it again once it is back.
    if (!(e instanceof ApiError && e.code === 'FILE_NOT_FOUND')) failed.value = true
    return
  }
  if (!doc) return
  const s = scrollEl.value
  const prev =
    old && s
      ? {
          scrollTop: s.scrollTop,
          anchor: topAnchor(boxes(), s.scrollTop),
          endLine: visibleEndLine(boxes(), s.scrollTop, s.clientHeight, lineCount(old)),
        }
      : null
  const changedAt = old ? firstDifference(linesOf(old), linesOf(doc)) + 1 : 0
  failed.value = false
  entry.textVersion = version
  keepText(entry, doc)
  await nextTick()
  if (!alive) return
  if (prev && s) {
    s.scrollTop = scrollAfterChange(
      prev,
      changedAt,
      boxes(),
      lineCount(doc),
      s.scrollHeight,
      s.clientHeight,
    )
    markLine(false)
  } else {
    markLine(true)
  }
  saveScroll()
}

let busy = false
let again = false

/** Reads the file, one read at a time: asked again meanwhile, it reads once more after. */
async function refresh() {
  if (busy) {
    again = true
    return
  }
  busy = true
  try {
    do {
      again = false
      await readOnce()
    } while (again && alive)
  } finally {
    busy = false
  }
}

function retry() {
  failed.value = false
  void refresh()
}

// --- Links ---

function scrollToId(id: string) {
  const body = bodyEl.value
  const scroller = scrollEl.value
  if (!body || !scroller) return
  const withId = [...body.querySelectorAll<HTMLElement>('[id]')]
  const lower = id.toLowerCase()
  const el = withId.find((e) => e.id === id) ?? withId.find((e) => e.id === lower)
  if (!el) return
  scroller.scrollTop += el.getBoundingClientRect().top - scroller.getBoundingClientRect().top
}

/** Links are part of the rendered HTML, so clicks are handled here; none changes the page's address. */
async function onClick(e: MouseEvent) {
  const a = (e.target as Element | null)?.closest('a[href]')
  if (!a) return
  const link = classifyLink(a.getAttribute('href') ?? '', ctx.value)
  // The browser opens it in a new tab (or the mail app).
  if (link.kind === 'external') return
  e.preventDefault()
  if (link.kind === 'anchor') scrollToId(link.id)
  if (link.kind !== 'file') return
  const m = props.machine
  let item: Awaited<ReturnType<typeof statPaths>>[number] | undefined
  try {
    item = (await statPaths(m, [link.path]))[0]
  } catch {
    item = undefined
  }
  if (item?.kind === 'dir') {
    // The folder is shown in a file list, which the transfers list would keep hidden.
    closeTransfers()
    openFolderLink(m, item.path)
  } else if (item?.kind === 'file') openFile(m, item.path)
  // Opened all the same: its tab says why it cannot be shown.
  else openFile(m, link.path)
}

// --- Mounting ---

watch(
  () => props.version,
  () => void refresh(),
)
watch(
  () => props.line,
  () => markLine(true),
)

onMounted(async () => {
  if (!entry.text) {
    void refresh()
    return
  }
  await nextTick()
  if (!alive) return
  const saved = entry.scroll
  if (props.line !== undefined && (entry.lineShown !== props.line || saved === null)) {
    markLine(true)
  } else {
    markLine(false)
    const at = saved ? elementAt(saved.line) : null
    if (saved && at) setScroll(at.top + saved.offset)
  }
  // Changed while another tab was shown.
  if (entry.textVersion !== props.version) void refresh()
})

onBeforeUnmount(() => {
  saveScroll()
  alive = false
  if (frame !== null) cancelAnimationFrame(frame)
})
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col" data-test="markdown-viewer">
    <div
      ref="scroll"
      class="min-h-0 flex-1 overflow-auto"
      data-test="markdown-scroll"
      @scroll="onScroll"
    >
      <div v-if="failed" class="p-6 text-[13.5px] text-muted">
        <p data-test="viewer-error">{{ texts.fileUnreadable }}</p>
        <Btn class="mt-4" data-test="viewer-retry" @click="retry">{{ texts.retry }}</Btn>
      </div>
      <p v-else-if="html === null" class="p-6 text-[13.5px] text-muted" data-test="markdown-loading">
        {{ texts.loading }}
      </p>
      <div
        v-else
        ref="body"
        class="md mx-auto max-w-[880px] px-6 py-5 text-[14px] leading-[1.7] break-words text-fg"
        data-test="markdown-body"
        @click="onClick"
        v-html="html"
      />
    </div>
  </div>
</template>
