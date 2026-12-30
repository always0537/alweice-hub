<script setup lang="ts">
// No Copy buttons and no check boxes: the allow list keeps neither `button` nor `input`, because
// the file is not trusted.
import {
  computed,
  inject,
  markRaw,
  nextTick,
  onBeforeUnmount,
  onMounted,
  ref,
  shallowRef,
  useTemplateRef,
  watch,
} from 'vue'
import { ApiError } from '../../api'
import { readChunk, statPaths } from '../../files/api'
import { onBarsShiftKey, shiftScroll } from '../../files/edit/editor'
import type { EditDoc } from '../../files/edit/edits'
import {
  fileTabEntry,
  isKept,
  type RenderedFile,
  type RenderedPlace,
} from '../../files/fileTabs'
import {
  boxesIn,
  classifyLink,
  renderMarkdownFile,
  scrollAfterChange,
  topAnchor,
  visibleEndLine,
  type MdContext,
} from '../../files/markdownFile'
import { openFolderLink } from '../../files/extraPanes'
import { closeTransfers } from '../../files/transfersView'
import { parentOf } from '../../files/path'
import { placeOf } from '../../files/renderedPlaces'
import {
  appendBytes,
  createDoc,
  firstDifference,
  linesOf,
  type TextDoc,
} from '../../files/textDoc'
import type { ViewerProps } from '../../files/viewers'
import { texts } from '../../texts'
import { openFile } from '../../workspace/tabs'
import Btn from '../ui/Btn.vue'

const props = defineProps<ViewerProps & { doc?: EditDoc }>()
const entry = fileTabEntry(props.machine, props.path)

function fileOf(): RenderedFile {
  entry.rendered ??= markRaw({ text: null, version: 0, scroll: null, lineShown: null })
  return entry.rendered
}
const file = props.doc ? null : fileOf()
const place: RenderedPlace = file ?? placeOf(props.doc!)

function linesIn(doc: EditDoc): string[] {
  const lines = doc.text().split('\n')
  if (lines.at(-1) === '') lines.pop()
  return lines
}
function linesNow(): readonly string[] | null {
  if (props.doc) return linesIn(props.doc)
  return file?.text ? linesOf(file.text) : null
}
const lines = shallowRef(linesNow())

const ABOVE_LINE = 60
const MARK = 'bg-accent-tint'

const scrollEl = useTemplateRef<HTMLDivElement>('scroll')
const bodyEl = useTemplateRef<HTMLDivElement>('body')
const failed = ref(false)
let alive = true

const ctx = computed<MdContext>(() => ({
  machine: props.machine,
  dir: parentOf(props.machine, props.path) ?? props.path,
}))

const html = computed(() =>
  lines.value === null ? null : renderMarkdownFile(lines.value.join('\n'), ctx.value),
)

const boxes = () =>
  scrollEl.value && bodyEl.value ? boxesIn(scrollEl.value, bodyEl.value) : []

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

function toSaved() {
  const saved = place.scroll
  const at = saved ? elementAt(saved.line) : null
  if (saved && at) setScroll(at.top + saved.offset)
}

function saveScroll() {
  const s = scrollEl.value
  if (s && lines.value) place.scroll = topAnchor(boxes(), s.scrollTop)
}

let knownTop = 0
const stopBarsShift = inject(onBarsShiftKey, null)?.((delta) => {
  if (scrollEl.value) knownTop = shiftScroll(scrollEl.value, delta, knownTop)
})

let frame: number | null = null
function onScroll() {
  knownTop = scrollEl.value?.scrollTop ?? 0
  if (frame !== null) return
  frame = requestAnimationFrame(() => {
    frame = null
    // As its width changes the browser may have scrolled by itself: that is not the place to keep.
    if (alive && scrollEl.value?.offsetWidth === width) saveScroll()
  })
}

let width = 0
const resizer = new ResizeObserver(() => {
  const before = width
  width = scrollEl.value?.offsetWidth ?? 0
  if (before !== 0 && width !== before) toSaved()
})

function markLine(go: boolean) {
  const body = bodyEl.value
  if (!body) return
  for (const el of body.querySelectorAll('[data-line-target]')) {
    el.removeAttribute('data-line-target')
    el.classList.remove(MARK)
  }
  const n = props.line
  if (n === undefined || !lines.value) return
  if (go) place.lineShown = n
  if (n > lines.value.length) {
    if (go) {
      toEnd()
      saveScroll()
    }
    return
  }
  const at = elementAt(n)
  if (!at) return
  at.el.setAttribute('data-line-target', '')
  at.el.classList.add(MARK)
  if (!go) return
  setScroll(at.top - ABOVE_LINE)
  // Already there, no scroll event comes, and the place would still be the one before.
  saveScroll()
}

function goToPlace() {
  const saved = place.scroll
  if (props.line !== undefined && (place.lineShown !== props.line || saved === null)) {
    markLine(true)
    return
  }
  markLine(false)
  toSaved()
}

async function show(next: readonly string[]) {
  const old = lines.value
  const s = scrollEl.value
  const prev =
    old && s
      ? {
          scrollTop: s.scrollTop,
          anchor: topAnchor(boxes(), s.scrollTop),
          endLine: visibleEndLine(boxes(), s.scrollTop, s.clientHeight, old.length),
        }
      : null
  const changedAt = old ? firstDifference(old, next) + 1 : 0
  lines.value = next
  await nextTick()
  if (!alive) return
  if (prev && s) {
    s.scrollTop = scrollAfterChange(
      prev,
      changedAt,
      boxes(),
      next.length,
      s.scrollHeight,
      s.clientHeight,
    )
    markLine(false)
  } else {
    goToPlace()
  }
  saveScroll()
}

let seq = 0
const live = (n: number) => alive && n === seq && isKept(entry)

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

async function readOnce(file: RenderedFile) {
  const n = ++seq
  const version = props.version
  let doc: TextDoc | null
  try {
    doc = await readAll(n)
  } catch (e) {
    if (!live(n) || file.text) return
    if (!(e instanceof ApiError && e.code === 'FILE_NOT_FOUND')) failed.value = true
    return
  }
  if (!doc) return
  failed.value = false
  file.version = version
  file.text = doc
  await show(linesOf(doc))
}

let busy = false
let again = false

async function refresh() {
  if (!file) return
  if (busy) {
    again = true
    return
  }
  busy = true
  try {
    do {
      again = false
      await readOnce(file)
    } while (again && alive)
  } finally {
    busy = false
  }
}

function retry() {
  failed.value = false
  void refresh()
}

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

async function onClick(e: MouseEvent) {
  const a = (e.target as Element | null)?.closest('a[href]')
  if (!a) return
  const link = classifyLink(a.getAttribute('href') ?? '', ctx.value)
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
    closeTransfers()
    openFolderLink(m, item.path)
  } else if (item?.kind === 'file') openFile(m, item.path)
  else openFile(m, link.path)
}

watch(
  () => props.version,
  () => void refresh(),
)
watch(
  () => props.doc?.rev,
  () => {
    if (props.doc?.state) void show(linesIn(props.doc))
  },
)
watch(
  () => props.line,
  () => markLine(true),
)

onMounted(async () => {
  width = scrollEl.value!.offsetWidth
  resizer.observe(scrollEl.value!)
  if (!lines.value) {
    void refresh()
    return
  }
  await nextTick()
  if (!alive) return
  goToPlace()
  if (file && file.version !== props.version) void refresh()
})

onBeforeUnmount(() => {
  stopBarsShift?.()
  resizer.disconnect()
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
