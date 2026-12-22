<script setup lang="ts">
// The files panel's tree (PRD-37 C5): rows of a fixed height, and only those in view are drawn
// (plus a few around them, and the row with the focus), so a folder of tens of thousands of items
// scrolls as one of ten. Moving with the keys and marking a file (`reveal`) set the scroll
// position themselves: the row they go to may not be drawn yet.
//
// When the rows change, the first row fully in view stays where it is on screen, wherever rows
// were added or taken above it; a new root starts at the top.
//
// A list that keeps its scroll (keptScroll.ts) goes back to it when the tree is drawn anew, and any
// list when the tree shows again. Its folders may have to be read again first, so going back can
// take a while (`restoring`): until then `pane.scrollTop` stays what is to be reached, and the
// user scrolling ends it.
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
  /** The machine is offline or does not match: what was read stays, greyed, nothing to press. */
  stale: boolean
  /** Whether the tree shows; the panel hides it (`v-show`) behind another view. */
  shown: boolean
}>()

const pane = usePane()

/** Where a new folder's name is typed: the first row of the folder it goes in. */
type InputRow = { kind: 'input'; key: string; folder: string; depth: number }
type Row = TreeRow | InputRow

const isEntry = (r: Row | undefined): r is EntryRow => r?.kind === 'entry'

/**
 * The rows given, with the one a new folder's name is typed in once its folder is read (its own
 * key: the rows around it keep theirs, so none moves on screen). It takes the place of "empty".
 */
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

// The tree's height, measured again as it changes: `clientHeight` itself is not reactive, and
// rows coming into view as the window grows must be drawn. No layout (jsdom): the window's.
const height = ref(window.innerHeight)
const viewport = () => height.value
/** Where the tree starts on screen. */
let startsAt = 0

function measure() {
  const before = height.value
  const wasAt = startsAt
  height.value = treeEl.value?.clientHeight || window.innerHeight
  startsAt = treeEl.value?.getBoundingClientRect().top ?? 0
  // Shorter (a bar or a notice came at the panel's bottom): the row with the focus stays in view.
  // Not for a line more at the panel's top (Paste), nor for a row that was out of view already.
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

// Whether the tree has a layout: hidden, its `scrollTop` cannot be set and reads 0. Behind `shown`
// by one update, as the panel shows the element only after this component has its new props.
let visible = false
/** Going back to `pane.scrollTop`: not there yet. */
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

/** Scrolls just enough for row `i` to be in view. */
function bringIntoView(i: number) {
  if (!visible) return
  endRestore()
  const top = i * ROW_HEIGHT
  if (top < scrollTop.value) scrollTo(top)
  else if (top + ROW_HEIGHT > scrollTop.value + viewport()) scrollTo(top + ROW_HEIGHT - viewport())
}

// The row with the focus (roving tabindex), by key; where it was, for when it goes.
const focusKey = ref<string | null>(null)
let focusAt = 0
/** The row with the focus as it was: where to go once it is gone. */
let focusRow: EntryRow | null = null
/** Whether the focus is in the tree. */
const focused = ref(false)

function focusOn(row: EntryRow, i: number) {
  focusKey.value = row.key
  focusAt = i
  focusRow = row
}

function onFocusOut(e: FocusEvent) {
  const to = e.relatedTarget
  focused.value = to instanceof Node && treeEl.value?.contains(to) === true
  // Its row taken away (deleted, renamed): the focus was not moved by the user, it stays in the
  // tree, on the row that takes its place. Some browsers say so as the element goes, some not.
  const from = e.target
  if (to === null && from instanceof Node) {
    queueMicrotask(() => {
      if (from.isConnected) return
      focused.value = true
      refocus()
    })
  }
}

/** The focus is in the tree but on nothing (its row taken away): onto the row with the focus. */
function refocus() {
  if (!focused.value || treeEl.value?.contains(document.activeElement)) return
  if (menu.value?.openKey || treeEdit.focus?.pane === pane.id) return
  const c = current.value
  if (c >= 0) moveTo(c)
}

/**
 * Where row `gone` went: the next item of its folder, else the one before it, else the folder;
 * -1 when none is there.
 */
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
  // Gone (closed, or read again without it): the nearest row above where it was.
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
/** The row a drag started on, until it ends. */
const dragKey = ref<string | null>(null)

/** The rows drawn, with their index, in the order of the rows. */
const drawn = computed(() => {
  const { first, last } = range.value
  // The row with the focus, the one whose menu is open and the one dragged stay drawn: scrolled out
  // and taken away, the focus would be lost, the menu would have no row, and a browser would not
  // say that the drag ended.
  const keep = new Set<number>()
  const c = current.value
  if (focused.value && c >= 0) keep.add(c)
  for (const key of [menuKey.value, dragKey.value]) {
    if (key !== null) keep.add(rows.value.findIndex((r) => r.key === key))
  }
  // And the row a name is typed in: its field has the focus.
  keep.add(editAt.value)
  const before = [...keep].filter((k) => k >= 0 && k < first).sort((a, b) => a - b)
  const after = [...keep].filter((k) => k >= last && k < rows.value.length).sort((a, b) => a - b)
  // In order, a row kept is never moved among the others: Chrome takes the focus from an element
  // moved in the page, and the tree would then scroll back to that row.
  const out: { row: Row; i: number }[] = []
  for (const i of [...before, ...Array.from({ length: last - first }, (_, n) => first + n), ...after]) {
    out.push({ row: rows.value[i]!, i })
  }
  return out
})

/** The row a name is typed in: a new folder's, or the one renamed; -1 for none. */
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

/**
 * A row pressed: with Ctrl (Meta on a Mac) or Shift, or in touch's selection mode, it changes
 * the selection only; else the selection goes and the row does what it does.
 */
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
    // A name field that took the focus meanwhile (a menu item gave its row the focus back, then
    // opened the field) keeps it.
    if (document.activeElement?.matches('[data-test=tree-name-field]')) return
    // The rows changed meanwhile (Set as root from the row's menu): not another row at its place.
    if (focusKey.value !== row.key) return
    const at = rows.value.findIndex((r) => r.key === row.key)
    treeEl.value
      ?.querySelector<HTMLElement>(`[data-index="${at}"] [data-test=tree-item]`)
      ?.focus()
  })
}

/** The entry row after (`step` 1) or before (-1) row `from`; -1 for none. */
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

/** Tries again what failed: the next page of a folder read, else the folder. */
function retry(folder: string) {
  const state = folderOf(machine, folder)
  if (state?.status === 'ready') void loadMore(machine, folder)
  else void loadFolder(machine, folder)
}

const canRead = () => !stale && panelReady() && filesSupport(machine) === 'ok'

// An open folder not read yet is read as it shows, in view or not.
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

// The next page of a big folder once its end is in view; once per state of the folder, so a
// page that fails is not asked for again until the folder is read anew.
const askedMore = new WeakSet<object>()

/** Asks for the next page of `folder`; whether it is on its way or still to be asked for. */
function askMore(folder: string, state: FolderState): boolean {
  if (state.status === 'ready' && state.loadingMore) return true
  if (askedMore.has(state)) return false
  if (!canRead()) return true
  askedMore.add(state)
  void loadMore(machine, folder)
  return true
}

/** Asks for the pages whose place is in view; whether any is still to come. */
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
    // On the way back the view is not where it will be: the pages needed are asked for below.
    if (!restoring) loadInView()
  },
  { immediate: true },
)

/**
 * Asks for what is still missing of the folders as they were; whether all of it is there, or could
 * not be read.
 */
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
  // Shorter than it was, with more to read at its end: that first.
  if (Math.abs(scrollTop.value - pane.scrollTop) >= 1 && loadInView()) return
  endRestore()
}
// Once drawn: the tree scrolls only as far as the rows there reach.
watch(rows, continueRestore, { flush: 'post' })

/** There, or the user scrolled: where the tree is now is its place. */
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

/**
 * Whether `list` surely had every row there was when `pane.scrollTop` was noted. Told from the rows
 * alone: the folders may have been read further since.
 */
const isWhole = (list: Row[]) =>
  !list.some(
    (r) =>
      r.kind === 'loading' ||
      ((r.kind === 'more' || r.kind === 'error') &&
        loadedBefore(pane, pathKey(machine, r.folder)) > 0),
  )

// The first row fully in view keeps its place on screen as the rows change. `pane.scrollTop` is
// where the tree is, or is to go back to: it moves along behind another list's tab too, where the
// user can stay long, and on the way back once every row is there again. Behind another view of its
// own list it stays.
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

/** The file marked, when this list is the one that scrolls to it. */
const toShow = computed(() => {
  const r = panelState.revealed
  if (r === null) return null
  const mine = r.scrollIn === undefined ? pane.id === MAIN && !pinned.value : r.scrollIn === pane.id
  return mine ? r : null
})
// It comes into view once its row is there; not again as rows come above it.
const revealedAt = computed(() =>
  revealedKey.value === null ? -1 : rows.value.findIndex((r) => r.key === revealedKey.value),
)
/** Asked for while the tree was hidden: done once it shows. */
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
  // Done: drawn anew, a list that keeps its scroll goes back to it, not to the file once more.
  if (r.scrollIn === undefined) return
  if (pane.id === MAIN) r.scrollIn = undefined
  else if (keepsScroll(pane)) r.scrollIn = null
}
// Once drawn: a real browser scrolls only as far as the rows there reach.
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

/** The rows an action on `row` is for: every one selected when it is, else itself. */
function targetRows(row: EntryRow): EntryRow[] {
  const chosen = selectedRows(machine, pane.id)
  return chosen.some((r) => r.key === row.key) ? chosen : [row]
}

function onDragStart(row: EntryRow, e: DragEvent) {
  dragKey.value = row.key
  startRowDrag(targetRows(row), e, machine)
}

/** The key of the folder a drop would go in, for its look; the root's key for the root. */
const dropKey = ref<string | null>(null)

/**
 * The folder something dragged over `e`'s target would go in: the folder row it is over, the
 * folder a file row is in, the root anywhere else in the tree.
 */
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

// The row with the focus taken away (deleted): the focus goes on the row now in its place.
watch(rows, () => refocus(), { flush: 'post' })

// The field comes into view as it opens.
watch(editAt, (i) => {
  if (i >= 0) bringIntoView(i)
})

// The focus goes where the edit said, once that row is there: the new folder, the item renamed,
// or the row the field was opened from.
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

/** Opens the menu of `row`: at `point`, or below its "⋯" button. */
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
  // A name being typed keeps the browser's own menu (paste, copy).
  if (stale || renaming(row)) return
  e.preventDefault()
  openMenu(row, { x: e.clientX, y: e.clientY })
}

/** The menu closed: the focus goes back to its row when asked. */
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
    <!-- Inside the tree's element, so the tree stays one element (the panel shows and hides it
    as one). It opens only from a row, so only while the tree shows. -->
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
