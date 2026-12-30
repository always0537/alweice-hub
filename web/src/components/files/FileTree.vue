<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useTemplateRef, watch } from 'vue'
import type { MachineId } from '../../api'
import { filesSupport } from '../../files/api'
import { isCut } from '../../files/clipboard'
import { dragSource, dropHint } from '../../files/dragging'
import { paneShown } from '../../files/extraPanes'
import { forgetLoaded, keepsScroll, loadedBefore } from '../../files/keptScroll'
import { filesManage } from '../../files/manage'
import { panelReady } from '../../files/panel'
import { MAIN, panelState, toggleExpanded, usePane } from '../../files/panes'
import { parentOf, pathKey } from '../../files/path'
import { pinned } from '../../files/pin'
import { folderOf, loadFolder, loadMore, type FolderState, type TreeRow } from '../../files/tree'
import {
  clearSelectionIn,
  contextOf,
  dropHandlerFor,
  rowsDraggable,
  selectedRows,
  selectMode,
  selectRange,
  startRowDrag,
  toggleSelected,
  type EntryRow,
} from '../../files/treeActions'
import { cancelEdit, submitEdit, treeEdit } from '../../files/treeEdit'
import { texts } from '../../texts'
import { touchPrimary } from '../../touch'
import { openFile } from '../../workspace/tabs'
import Icon from '../ui/Icon.vue'
import RowMenu from './RowMenu.vue'
import TreeNameField from './TreeNameField.vue'

const { rows: given, machine, stale, shown } = defineProps<{
  rows: TreeRow[]
  machine: MachineId
  stale: boolean
  shown: boolean
}>()

const pane = usePane()

type InputRow = { kind: 'input'; key: string; folder: string; depth: number }
type Row = TreeRow | InputRow

const isEntry = (r: Row | undefined): r is EntryRow => r?.kind === 'entry'

const rows = computed<Row[]>(() => {
  const e = treeEdit.edit
  if (e?.kind !== 'new' || e.pane !== pane.id || e.machine !== machine) return given
  const key = pathKey(machine, e.folder)
  if (folderOf(machine, e.folder)?.status !== 'ready') return given
  let at = 0
  let depth = 0
  if (!e.root) {
    const f = given.findIndex((r) => r.key === key)
    const folder = given[f]
    if (!isEntry(folder) || !folder.expanded) return given
    at = f + 1
    depth = folder.depth + 1
  }
  const next = given[at]
  const empty = next?.kind === 'empty' && next.depth === depth ? 1 : 0
  const out: Row[] = [...given]
  out.splice(at, empty, { kind: 'input', key: `new:${key}`, folder: e.folder, depth })
  return out
})

const ROW_HEIGHT = 28
const OVERSCAN = 10

const treeEl = useTemplateRef<HTMLDivElement>('tree')
const scrollTop = ref(0)

// `clientHeight` itself is not reactive. jsdom has no layout: there the window's height.
const height = ref(window.innerHeight)
const viewport = () => height.value
let startsAt = 0

function measure() {
  const before = height.value
  const wasAt = startsAt
  height.value = treeEl.value?.clientHeight || window.innerHeight
  startsAt = treeEl.value?.getBoundingClientRect().top ?? 0
  if (height.value >= before || startsAt !== wasAt || !focused.value || current.value < 0) return
  const top = current.value * ROW_HEIGHT
  const wasInView = top + ROW_HEIGHT > scrollTop.value && top < scrollTop.value + before
  if (wasInView) bringIntoView(current.value)
}
const resizes = new ResizeObserver(measure)
onMounted(() => {
  measure()
  if (treeEl.value) resizes.observe(treeEl.value)
  window.addEventListener('resize', measure)
})
onBeforeUnmount(() => {
  resizes.disconnect()
  window.removeEventListener('resize', measure)
})

// Hidden, the tree has no layout: its `scrollTop` cannot be set and reads 0.
let visible = false
let restoring = keepsScroll(pane)

function scrollTo(top: number) {
  const el = treeEl.value
  if (!el || !visible) return
  el.scrollTop = Math.max(0, top)
  readScroll()
}

function readScroll() {
  if (!visible) return
  scrollTop.value = treeEl.value?.scrollTop ?? 0
  if (!restoring) pane.scrollTop = scrollTop.value
}

function bringIntoView(i: number) {
  if (!visible) return
  endRestore()
  const top = i * ROW_HEIGHT
  if (top < scrollTop.value) scrollTo(top)
  else if (top + ROW_HEIGHT > scrollTop.value + viewport()) scrollTo(top + ROW_HEIGHT - viewport())
}

const focusKey = ref<string | null>(null)
let focusAt = 0
let focusRow: EntryRow | null = null
const focused = ref(false)

function focusOn(row: EntryRow, i: number) {
  focusKey.value = row.key
  focusAt = i
  focusRow = row
}

function onFocusOut(e: FocusEvent) {
  const to = e.relatedTarget
  focused.value = to instanceof Node && treeEl.value?.contains(to) === true
  // Some browsers send `focusout` as the element with the focus is taken away, some do not.
  const from = e.target
  if (to === null && from instanceof Node) {
    queueMicrotask(() => {
      if (from.isConnected) return
      focused.value = true
      refocus()
    })
  }
}

function refocus() {
  if (!focused.value || treeEl.value?.contains(document.activeElement)) return
  if (menu.value?.openKey || treeEdit.focus?.pane === pane.id) return
  const c = current.value
  if (c >= 0) moveTo(c)
}

function placeOf(gone: EntryRow): number {
  const parent = parentOf(machine, gone.path)
  const folder = parent === null ? null : pathKey(machine, parent)
  const sibling = (r: Row | undefined): r is EntryRow => {
    if (!isEntry(r) || r.depth !== gone.depth) return false
    const p = parentOf(machine, r.path)
    return (p === null ? null : pathKey(machine, p)) === folder
  }
  let before = -1
  for (let i = 0; i < rows.value.length; i++) {
    if (!sibling(rows.value[i])) continue
    if (i >= focusAt) return i
    before = i
  }
  if (before >= 0) return before
  return folder === null ? -1 : rows.value.findIndex((r) => r.key === folder)
}

const current = computed(() => {
  const at = rows.value.findIndex((r) => r.key === focusKey.value)
  if (at >= 0) return at
  if (focusRow !== null && focusRow.key === focusKey.value) {
    const to = placeOf(focusRow)
    if (to >= 0) return to
  }
  for (let i = Math.min(focusAt, rows.value.length - 1); i >= 0; i--) if (isEntry(rows.value[i])) return i
  return rows.value.findIndex(isEntry)
})

const range = computed(() => {
  const first = Math.max(0, Math.floor(scrollTop.value / ROW_HEIGHT) - OVERSCAN)
  const last = Math.min(
    rows.value.length,
    Math.ceil((scrollTop.value + viewport()) / ROW_HEIGHT) + OVERSCAN,
  )
  return { first, last }
})

const menu = useTemplateRef<InstanceType<typeof RowMenu>>('menu')
const menuKey = computed(() => menu.value?.openKey ?? null)
const dragKey = ref<string | null>(null)

const drawn = computed(() => {
  const { first, last } = range.value
  // A browser does not say that a drag ended once the row dragged is taken away.
  const keep = new Set<number>()
  const c = current.value
  if (focused.value && c >= 0) keep.add(c)
  for (const key of [menuKey.value, dragKey.value]) {
    if (key !== null) keep.add(rows.value.findIndex((r) => r.key === key))
  }
  keep.add(editAt.value)
  const before = [...keep].filter((k) => k >= 0 && k < first).sort((a, b) => a - b)
  const after = [...keep].filter((k) => k >= last && k < rows.value.length).sort((a, b) => a - b)
  // In order: Chrome takes the focus from an element moved in the page.
  const out: { row: Row; i: number }[] = []
  for (const i of [...before, ...Array.from({ length: last - first }, (_, n) => first + n), ...after]) {
    out.push({ row: rows.value[i]!, i })
  }
  return out
})

const editAt = computed(() => {
  const e = treeEdit.edit
  if (!e || e.pane !== pane.id || e.machine !== machine) return -1
  if (e.kind === 'new') return rows.value.findIndex((r) => r.kind === 'input')
  const key = pathKey(machine, e.path)
  return rows.value.findIndex((r) => r.key === key)
})

const renaming = (row: EntryRow) => editAt.value >= 0 && treeEdit.edit?.kind === 'rename' && rows.value[editAt.value] === row

const revealedKey = computed(() => {
  const r = panelState.revealed
  return r && r.machine === machine ? pathKey(machine, r.path) : null
})

function activate(row: EntryRow) {
  if (stale) return
  menu.value?.close(false)
  focusOn(row, rows.value.indexOf(row))
  if (row.dir) toggleExpanded(pane, row.path)
  else openFile(machine, row.path)
}

const selectedKeys = computed(() => new Set(selectedRows(machine, pane.id).map((r) => r.key)))

function press(row: EntryRow, e: MouseEvent | KeyboardEvent) {
  if (stale) return
  const from = focusKey.value
  if (e.shiftKey && !selectMode(pane.id)) {
    menu.value?.close(false)
    selectRange(machine, row, rows.value, from, pane.id)
  } else if (e.ctrlKey || e.metaKey || selectMode(pane.id)) {
    menu.value?.close(false)
    toggleSelected(machine, row, pane.id)
  } else {
    clearSelectionIn(pane.id)
    activate(row)
    return
  }
  focusOn(row, rows.value.indexOf(row))
}

function moveTo(i: number) {
  const row = rows.value[i]
  if (!isEntry(row)) return
  focusOn(row, i)
  bringIntoView(i)
  void nextTick(() => {
    if (document.activeElement?.matches('[data-test=tree-name-field]')) return
    if (focusKey.value !== row.key) return
    const at = rows.value.findIndex((r) => r.key === row.key)
    treeEl.value
      ?.querySelector<HTMLElement>(`[data-index="${at}"] [data-test=tree-item]`)
      ?.focus()
  })
}

function nextEntry(from: number, step: 1 | -1): number {
  for (let i = from + step; i >= 0 && i < rows.value.length; i += step) if (isEntry(rows.value[i])) return i
  return -1
}

function onKey(e: KeyboardEvent) {
  endRestore()
  const target = e.target as HTMLElement | null
  if (target?.dataset.test !== 'tree-item') return
  const i = current.value
  const row = rows.value[i]
  if (!isEntry(row)) return
  let to = -1
  switch (e.key) {
    case 'ArrowDown':
      to = nextEntry(i, 1)
      break
    case 'ArrowUp':
      to = nextEntry(i, -1)
      break
    case 'ArrowRight':
      if (row.dir && !row.expanded) {
        if (!stale) toggleExpanded(pane, row.path)
      } else if (row.dir && rows.value[i + 1]?.depth === row.depth + 1) {
        to = nextEntry(i, 1)
      }
      break
    case 'ArrowLeft':
      if (row.dir && row.expanded) {
        if (!stale) toggleExpanded(pane, row.path)
      } else {
        for (let j = i - 1; j >= 0; j--) {
          const r = rows.value[j]
          if (isEntry(r) && r.depth === row.depth - 1) {
            to = j
            break
          }
        }
      }
      break
    case 'Home':
      to = nextEntry(-1, 1)
      break
    case 'End':
      to = nextEntry(rows.value.length, -1)
      break
    case 'Enter':
      // Not left to the button: a key on it does not always turn into a click.
      press(row, e)
      break
    case 'ContextMenu':
      openMenu(row)
      break
    case 'F10':
      if (!e.shiftKey) return
      openMenu(row)
      break
    default:
      return
  }
  e.preventDefault()
  if (to >= 0) moveTo(to)
}

function retry(folder: string) {
  const state = folderOf(machine, folder)
  if (state?.status === 'ready') void loadMore(machine, folder)
  else void loadFolder(machine, folder)
}

const canRead = () => !stale && panelReady() && filesSupport(machine) === 'ok'

watch(
  () => rows.value,
  () => {
    if (!canRead()) return
    for (const r of rows.value) {
      if (r.kind !== 'loading' || r.depth === 0) continue
      if (folderOf(machine, r.folder) === undefined) void loadFolder(machine, r.folder)
    }
  },
  { immediate: true },
)

const askedMore = new WeakSet<object>()

function askMore(folder: string, state: FolderState): boolean {
  if (state.status === 'ready' && state.loadingMore) return true
  if (askedMore.has(state)) return false
  if (!canRead()) return true
  askedMore.add(state)
  void loadMore(machine, folder)
  return true
}

function loadInView(): boolean {
  const { first, last } = range.value
  let coming = false
  for (let i = first; i < last; i++) {
    const r = rows.value[i]
    const state = r?.kind === 'more' ? folderOf(machine, r.folder) : undefined
    if (r?.kind === 'more' && state && askMore(r.folder, state)) coming = true
  }
  return coming
}

watch(
  () => [rows.value, range.value] as const,
  () => {
    if (!restoring) loadInView()
  },
  { immediate: true },
)

function loadedBack(): boolean {
  const loc = pane.location
  if (!loc) return false
  const root = folderOf(machine, loc.root)
  let back = root !== undefined && !given.some((r) => r.kind === 'loading')
  for (const path of [loc.root, ...loc.expanded]) {
    const state = folderOf(machine, path)
    if (state?.status !== 'ready') continue
    const want = Math.min(loadedBefore(pane, pathKey(machine, path)), state.total)
    if (state.entries.length < want && askMore(path, state)) back = false
  }
  return back
}

function continueRestore() {
  if (!restoring || !visible) return
  scrollTo(pane.scrollTop)
  if (!loadedBack()) return
  if (Math.abs(scrollTop.value - pane.scrollTop) >= 1 && loadInView()) return
  endRestore()
}
watch(rows, continueRestore, { flush: 'post' })

function endRestore() {
  if (!restoring) return
  restoring = false
  forgetLoaded(pane)
  readScroll()
  loadInView()
}

onMounted(() => {
  visible = shown
  continueRestore()
})
onBeforeUnmount(() => {
  if (!keepsScroll(pane)) pane.scrollTop = 0
})

watch(
  () => shown,
  async (now) => {
    visible = false
    if (!now) return
    await nextTick()
    if (!shown || !treeEl.value) return
    visible = true
    restoring = true
    continueRestore()
    if (revealOwed) showRevealed()
    if (editAt.value >= 0) bringIntoView(editAt.value)
  },
  { flush: 'sync' },
)

const isWhole = (list: Row[]) =>
  !list.some(
    (r) =>
      r.kind === 'loading' ||
      ((r.kind === 'more' || r.kind === 'error') &&
        loadedBefore(pane, pathKey(machine, r.folder)) > 0),
  )

watch(
  () => rows.value,
  (now, before) => {
    if (!before || before.length === 0) return
    if (!shown && paneShown(pane.id)) return
    if (restoring && !isWhole(before)) return
    const at = Math.ceil(pane.scrollTop / ROW_HEIGHT)
    const anchor = before[at]
    if (!anchor) return
    const moved = now.findIndex((r) => r.key === anchor.key)
    if (moved < 0 || moved === at) return
    pane.scrollTop += (moved - at) * ROW_HEIGHT
    scrollTo(pane.scrollTop)
  },
)

watch(
  () => pane.location && `${pane.location.machine}\u0000${pane.location.root}`,
  () => {
    endRestore()
    pane.scrollTop = 0
    scrollTop.value = 0
    scrollTo(0)
    focusKey.value = null
    focusAt = 0
    focusRow = null
  },
)

const toShow = computed(() => {
  const r = panelState.revealed
  if (r === null) return null
  const mine = r.scrollIn === undefined ? pane.id === MAIN && !pinned.value : r.scrollIn === pane.id
  return mine ? r : null
})
const revealedAt = computed(() =>
  revealedKey.value === null ? -1 : rows.value.findIndex((r) => r.key === revealedKey.value),
)
let revealOwed = false
function showRevealed() {
  revealOwed = false
  const r = toShow.value
  if (r === null || revealedAt.value < 0) return
  if (!visible) {
    revealOwed = true
    return
  }
  bringIntoView(revealedAt.value)
  if (r.scrollIn === undefined) return
  if (pane.id === MAIN) r.scrollIn = undefined
  else if (keepsScroll(pane)) r.scrollIn = null
}
watch([toShow, () => revealedAt.value >= 0], showRevealed, { flush: 'post' })
onMounted(showRevealed)

const actionShown = () =>
  touchPrimary()
    ? 'opacity-100'
    : 'opacity-0 group-hover:opacity-100 group-focus-within:opacity-100'

const actionBtn =
  'inline-grid size-6 shrink-0 place-items-center rounded-md text-muted hover:bg-sunken hover:text-fg aria-disabled:pointer-events-none aria-disabled:opacity-40 disabled:pointer-events-none disabled:opacity-40'

const indent = (depth: number) => ({ paddingLeft: `${4 + depth * 12}px` })

const canChange = computed(() => !stale && filesManage(machine) === 'ok')
const draggable = computed(() => canChange.value && rowsDraggable())

function targetRows(row: EntryRow): EntryRow[] {
  const chosen = selectedRows(machine, pane.id)
  return chosen.some((r) => r.key === row.key) ? chosen : [row]
}

function onDragStart(row: EntryRow, e: DragEvent) {
  dragKey.value = row.key
  startRowDrag(targetRows(row), e, machine)
}

const dropKey = ref<string | null>(null)

function dropFolderOf(e: DragEvent): { path: string; row: EntryRow | null } | null {
  const loc = pane.location
  if (!loc || loc.machine !== machine) return null
  const el = e.target instanceof Element ? e.target.closest('[data-test=tree-row]') : null
  const row = el ? rows.value[Number((el as HTMLElement).dataset.index)] : undefined
  if (!isEntry(row)) return { path: loc.root, row: null }
  if (row.dir) return { path: row.path, row }
  const parent = parentOf(machine, row.path)
  if (parent === null || pathKey(machine, parent) === pathKey(machine, loc.root)) {
    return { path: loc.root, row: null }
  }
  const folder = rows.value.find((r): r is EntryRow => isEntry(r) && r.key === pathKey(machine, parent))
  return folder ? { path: folder.path, row: folder } : null
}

function dropAt(e: DragEvent) {
  if (!canChange.value) return null
  const target = dropFolderOf(e)
  const handler = dropHandlerFor(e)
  if (!target || !handler) return null
  const ctx = contextOf(machine, 'menu', pane.id)
  const can = target.row ? ctx.canPutInto(target.row) : ctx.canPutInto({ path: target.path, root: true })
  if (!can) return null
  const into = { machine, folder: target.path }
  const effect = handler.effect?.(into, e)
  return effect === null ? null : { into, handler, effect }
}

function onDragOver(e: DragEvent) {
  const at = dropAt(e)
  // Said only of rows from this window: of others it is not known before the drop.
  dropHint.value =
    at?.effect && dragSource() ? { effect: at.effect, x: e.clientX, y: e.clientY } : null
  if (!at) {
    dropKey.value = null
    return
  }
  e.preventDefault()
  if (at.effect && e.dataTransfer) e.dataTransfer.dropEffect = at.effect
  dropKey.value = pathKey(machine, at.into.folder)
}

function onDragLeave(e: DragEvent) {
  const to = e.relatedTarget
  if (to instanceof Node && treeEl.value?.contains(to)) return
  dropKey.value = null
  dropHint.value = null
}

function onDrop(e: DragEvent) {
  const at = dropAt(e)
  dropKey.value = null
  dropHint.value = null
  if (!at) return
  e.preventDefault()
  at.handler.drop(at.into, e)
}

watch(rows, () => refocus(), { flush: 'post' })

watch(editAt, (i) => {
  if (i >= 0) bringIntoView(i)
})

watch(
  () => [treeEdit.focus, rows.value] as const,
  () => {
    const f = treeEdit.focus
    if (!f || f.pane !== pane.id || f.machine !== machine) return
    const at =
      f.path === null ? current.value : rows.value.findIndex((r) => r.key === pathKey(machine, f.path!))
    if (at < 0) return
    treeEdit.focus = null
    moveTo(at)
  },
  { flush: 'post' },
)

const rowEl = (key: string) =>
  [...(treeEl.value?.querySelectorAll<HTMLElement>('[data-test=tree-row]') ?? [])].find(
    (el) => rows.value[Number(el.dataset.index)]?.key === key,
  ) ?? null

function openMenu(row: EntryRow, point?: { x: number; y: number }) {
  if (stale) return
  const el = rowEl(row.key)
  if (!el) return
  focusOn(row, rows.value.indexOf(row))
  const more = el.querySelector<HTMLElement>('[data-test=tree-menu]') ?? el
  void menu.value?.openFor(row, targetRows(row), el, point ?? more)
}

function toggleMenu(row: EntryRow) {
  if (menuKey.value === row.key) menu.value?.close(true)
  else openMenu(row)
}

function onContextMenu(row: EntryRow, e: MouseEvent) {
  if (stale || renaming(row)) return
  e.preventDefault()
  openMenu(row, { x: e.clientX, y: e.clientY })
}

function onMenuClosed(refocus: boolean) {
  if (!refocus) return
  const at = rows.value.findIndex((r) => r.key === focusKey.value)
  if (at >= 0) moveTo(at)
}

const rootDrop = computed(() => {
  const loc = pane.location
  return loc !== null && dropKey.value !== null && dropKey.value === pathKey(machine, loc.root)
})
</script>

<template>
  <div
    ref="tree"
    role="tree"
    tabindex="-1"
    :aria-label="texts.files"
    class="scroll-thin min-h-0 flex-1 overflow-y-auto focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent focus-visible:ring-inset"
    :class="[stale ? 'opacity-60' : '', rootDrop ? 'bg-accent-tint' : '']"
    :data-stale="stale || undefined"
    :data-drop="rootDrop || undefined"
    data-test="tree"
    @scroll="readScroll"
    @wheel.passive="endRestore"
    @touchmove.passive="endRestore"
    @pointerdown.self="endRestore"
    @dragover="onDragOver"
    @dragleave="onDragLeave"
    @drop="onDrop"
    @keydown="onKey"
    @focusin="focused = true"
    @focusout="onFocusOut"
  >
    <RowMenu ref="menu" :machine="machine" @closed="onMenuClosed" />
    <div class="relative" :style="{ height: `${rows.length * ROW_HEIGHT}px` }">
      <template v-for="{ row, i } in drawn" :key="row.key">
        <div
          v-if="row.kind === 'entry'"
          role="treeitem"
          class="group absolute inset-x-0 flex h-7 items-center gap-0.5 pr-1"
          :class="[
            selectedKeys.has(row.key)
              ? 'bg-accent-tint shadow-[inset_2px_0_0_var(--color-accent)]'
              : revealedKey === row.key || dropKey === row.key
                ? 'bg-accent-tint'
                : 'hover:bg-sunken',
            isCut(machine, row.path) ? 'opacity-50' : '',
          ]"
          :data-cut="isCut(machine, row.path) || undefined"
          :style="{ top: `${i * ROW_HEIGHT}px` }"
          :data-index="i"
          :data-path="row.path"
          :data-drop="dropKey === row.key || undefined"
          :draggable="draggable ? 'true' : undefined"
          @dragstart="onDragStart(row, $event)"
          @dragend="dragKey = null"
          @contextmenu="onContextMenu(row, $event)"
          :aria-level="row.depth + 1"
          :aria-expanded="row.dir ? row.expanded : undefined"
          :aria-selected="
            selectedKeys.size > 0 ? selectedKeys.has(row.key) : revealedKey === row.key
          "
          :data-revealed="revealedKey === row.key || undefined"
          :data-selected="selectedKeys.has(row.key) || undefined"
          data-test="tree-row"
        >
          <div
            v-if="renaming(row)"
            class="flex h-full min-w-0 flex-1 items-center gap-1 pr-1"
            :style="indent(row.depth)"
          >
            <span class="w-3 shrink-0" />
            <Icon :name="row.dir ? 'folder' : 'file'" :size="14" class="shrink-0 text-faint" />
            <TreeNameField
              :value="row.name"
              :dir="row.dir"
              :label="texts.rename"
              :error="treeEdit.edit?.error ?? null"
              :busy="treeEdit.busy"
              @save="submitEdit"
              @cancel="cancelEdit"
            />
          </div>
          <button
            v-else
            type="button"
            class="flex h-full min-w-0 flex-1 items-center gap-1 pr-1 text-left text-[13px] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent focus-visible:ring-inset"
            :style="indent(row.depth)"
            :tabindex="i === current ? 0 : -1"
            :disabled="stale"
            data-test="tree-item"
            @click="press(row, $event)"
          >
            <span
              v-if="selectMode(pane.id)"
              class="grid size-3 shrink-0 place-items-center rounded-[3px] border"
              :class="
                selectedKeys.has(row.key)
                  ? 'border-accent bg-accent text-accent-ink'
                  : 'border-line-strong text-transparent'
              "
              :data-checked="selectedKeys.has(row.key) || undefined"
              aria-hidden="true"
              data-test="tree-check"
              ><Icon name="check" :size="9"
            /></span>
            <Icon
              v-else-if="row.dir"
              name="chevron"
              :size="12"
              class="shrink-0 text-faint transition-transform duration-150 motion-reduce:transition-none"
              :class="row.expanded ? 'rotate-90' : ''"
            />
            <span v-else class="w-3 shrink-0" />
            <Icon :name="row.dir ? 'folder' : 'file'" :size="14" class="shrink-0 text-faint" />
            <span class="min-w-0 truncate" :class="row.hidden ? 'text-muted' : ''" data-test="tree-name">{{
              row.name
            }}</span>
          </button>
          <div class="flex shrink-0 items-center" :class="menuKey === row.key ? 'opacity-100' : actionShown()">
            <button
              type="button"
              :class="actionBtn"
              tabindex="-1"
              :disabled="stale"
              :aria-label="texts.moreActions"
              :data-tip="texts.moreActions"
              aria-haspopup="menu"
              :aria-expanded="menuKey === row.key"
              data-test="tree-menu"
              @click="toggleMenu(row)"
            >
              <Icon name="more" :size="13" />
            </button>
          </div>
        </div>
        <div
          v-else-if="row.kind === 'input'"
          class="absolute inset-x-0 flex h-7 items-center gap-1 pr-1"
          :style="{ top: `${i * ROW_HEIGHT}px`, ...indent(row.depth) }"
          :data-index="i"
          data-test="tree-input"
        >
          <span class="w-3 shrink-0" />
          <Icon name="folder" :size="14" class="shrink-0 text-faint" />
          <TreeNameField
            value=""
            :dir="true"
            :label="texts.newFolder"
            :error="treeEdit.edit?.error ?? null"
            :busy="treeEdit.busy"
            @save="submitEdit"
            @cancel="cancelEdit"
          />
        </div>
        <div
          v-else
          class="absolute inset-x-0 flex h-7 items-center gap-2 pr-2 text-[13px]"
          :style="{ top: `${i * ROW_HEIGHT}px`, ...indent(row.depth + 1) }"
          :data-index="i"
          :data-test="`tree-${row.kind}`"
        >
          <span
            class="min-w-0 truncate"
            :class="row.kind === 'error' ? 'text-error' : 'text-muted'"
            :role="row.kind === 'error' ? 'alert' : undefined"
          >
            {{
              row.kind === 'error'
                ? row.message
                : row.kind === 'empty'
                  ? texts.folderIsEmpty
                  : texts.loading
            }}
          </span>
          <button
            v-if="row.kind === 'error' && row.retry"
            type="button"
            class="shrink-0 rounded-md border border-line px-2 text-xs text-muted hover:text-fg disabled:opacity-40"
            :disabled="stale"
            data-test="tree-retry"
            @click="retry(row.folder)"
          >
            {{ texts.retry }}
          </button>
        </div>
      </template>
    </div>
  </div>
</template>
