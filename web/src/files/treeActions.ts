// What the files panel's tree offers on its items (PRD-38 I19): the actions of a row's menu and of
// the selection bar, the buttons at the panel's top, the items selected, and dragging rows and
// dropping on folders. Each part of PRD-38 registers its own here; the menu, the bar and the top
// buttons are drawn from what is registered, so a part adds its items without changing them.
import { computed, reactive, ref, shallowReactive, watch, type Ref } from 'vue'
import { ApiError, type MachineId, Unreachable } from '../api'
import type { IconName } from '../components/ui/icons'
import { filesManage } from './manage'
import { onPaneLeft, type PaneId } from './panes'
import { baseName, movedPath, pathKey } from './path'
import { folderOf, type TreeRow } from './tree'

export type EntryRow = TreeRow & { kind: 'entry' }

export interface RowContext {
  machine: MachineId
  pane: PaneId
  where: 'menu' | 'bar'
  /** Whether items can be put in this folder (upload, new, paste): those items show only then. */
  canPutInto(folder: EntryRow | { path: string; root: true }): boolean
}

interface AnyRowAction {
  id: string
  /** Given the rows it is for when shown for some (a folder's Download says "as zip"). */
  label: (rows?: EntryRow[]) => string
  /**
   * Smallest first: Rename 10, Copy 20, Cut 30, Paste 40, Copy path 45, Download 50, Delete 60,
   * Delete permanently 65, Upload here 70, New folder here 80, Set as root 90, Select 100.
   */
  order: number
  /** Deletes what it is for: on the bar, set apart from the others; for good, in the error colour. */
  deletes?: 'to-trash' | 'for-good'
  /** Changes files: not offered on a protected item, by an older remote Hub, or offline. */
  mutates: boolean
  when(row: EntryRow, ctx: RowContext): boolean
  run(rows: EntryRow[], ctx: RowContext): void | Promise<void>
  /** An address that downloads the rows: the item is then a link and `run` is not called. */
  href?(rows: EntryRow[], ctx: RowContext): string | undefined
}

/** An action also on the selection bar (several items selected), where only its icon shows. */
export type BarAction = AnyRowAction & { bar: true; icon: IconName }

export type RowAction = BarAction | (AnyRowAction & { bar?: false; icon?: IconName })

const rowActions = shallowReactive<RowAction[]>([])

/** Adds `action` (one with the same `id` is replaced); returns how to take it away. */
export function registerRowAction(action: RowAction): () => void {
  const kept = rowActions.filter((a) => a.id !== action.id)
  kept.push(action)
  kept.sort((a, b) => a.order - b.order)
  rowActions.splice(0, rowActions.length, ...kept)
  return () => {
    const at = rowActions.indexOf(action)
    if (at >= 0) rowActions.splice(at, 1)
  }
}

export function registeredRowActions(): readonly RowAction[] {
  return rowActions
}

/**
 * Whether items can be put in `folder` of machine `m`: the root as its page says, a folder as its
 * entry says (`inside`). An older remote Hub says neither, and changes nothing anyway.
 */
function canPutInto(m: MachineId, folder: EntryRow | { path: string; root: true }): boolean {
  if ('root' in folder) {
    const state = folderOf(m, folder.path)
    return state?.status !== 'ready' || state.lock !== 'inside'
  }
  return folder.inside !== true
}

export function contextOf(m: MachineId, where: 'menu' | 'bar', pane: PaneId): RowContext {
  return { machine: m, pane, where, canPutInto: (folder) => canPutInto(m, folder) }
}

export function offered(action: RowAction, row: EntryRow, ctx: RowContext): boolean {
  if (action.mutates && (row.lock !== null || filesManage(ctx.machine) !== 'ok')) return false
  return action.when(row, ctx)
}

/** The actions of the selection bar for `rows`: those on it that are offered on every one. */
export function barActionsFor(rows: EntryRow[], ctx: RowContext): BarAction[] {
  if (rows.length === 0) return []
  return rowActions
    .filter((a) => a.bar === true)
    .filter((a) => rows.every((r) => offered(a, r, ctx)))
}

/** The actions of a row's menu for `rows`: one row's own, or for several those of the bar. */
export function menuActionsFor(rows: EntryRow[], ctx: RowContext): RowAction[] {
  if (rows.length === 1) return rowActions.filter((a) => offered(a, rows[0]!, ctx))
  return barActionsFor(rows, ctx)
}

/** What a top button is for: the list it is above, and that list's root. */
export interface TopContext {
  machine: MachineId
  root: string
  pane: PaneId
}

export interface TopActionItem {
  id: string
  label: () => string
  run(ctx: TopContext): void
}

export interface TopAction {
  id: string
  label: () => string
  icon: string
  order: number
  mutates: boolean
  /** `false` leaves the button out; without it the button is always there. */
  when?(ctx: TopContext): boolean
  run(ctx: TopContext): void
  /** The items of a small arrow beside the button; none, or an empty list, for no arrow. */
  more?: () => TopActionItem[]
}

const topActions = shallowReactive<TopAction[]>([])

/** Adds a button at the top of the files panel; returns how to take it away. */
export function registerTopAction(action: TopAction): () => void {
  const kept = topActions.filter((a) => a.id !== action.id)
  kept.push(action)
  kept.sort((a, b) => a.order - b.order)
  topActions.splice(0, topActions.length, ...kept)
  return () => {
    const at = topActions.indexOf(action)
    if (at >= 0) topActions.splice(at, 1)
  }
}

export function registeredTopActions(): readonly TopAction[] {
  return topActions
}

// The items selected, all of one list, in the order they were selected: selecting in another list
// replaces them (PRD-43 decision 35). `anchor`: the row a Shift+click selects from. `mode`: touch's
// selection mode, where a tap ticks a row.
const selected = reactive({
  pane: null as PaneId | null,
  machine: null as MachineId | null,
  rows: [] as EntryRow[],
  anchor: null as string | null,
  mode: false,
})

/** The paths selected in list `pane` on machine `m`, in the order they were selected. */
export function selection(m: MachineId, pane: PaneId): Ref<string[]> {
  return computed(() => selectedRows(m, pane).map((r) => r.path))
}

export function selectedRows(m: MachineId, pane: PaneId): EntryRow[] {
  return selected.pane === pane && selected.machine === m ? selected.rows : []
}

export function selectMode(pane: PaneId): boolean {
  return selected.pane === pane && selected.mode
}

export function clearSelection(): void {
  selected.pane = null
  selected.machine = null
  selected.rows = []
  selected.anchor = null
  selected.mode = false
}

export function clearSelectionIn(pane: PaneId): void {
  if (selected.pane === pane) clearSelection()
}

export function setSelection(m: MachineId, rows: EntryRow[], pane: PaneId): void {
  if (rows.length === 0) {
    clearSelectionIn(pane)
    return
  }
  if (selected.pane !== pane) clearSelection()
  selected.pane = pane
  selected.machine = m
  selected.rows = rows
}

/** Adds `row` of machine `m` to the selection, or takes it out; it is the anchor then. */
export function toggleSelected(m: MachineId, row: EntryRow, pane: PaneId): void {
  const now = selectedRows(m, pane)
  const next = now.some((r) => r.key === row.key)
    ? now.filter((r) => r.key !== row.key)
    : [...now, row]
  const mode = selectMode(pane)
  setSelection(m, next, pane)
  // Ticking off the last one ends the selection mode too.
  selected.mode = mode && next.length > 0
  selected.anchor = next.length > 0 ? row.key : null
}

/**
 * Selects the items of `rows` from the anchor to `row` (as Windows' Explorer does, in place of
 * the selection); `from`, the row with the focus, when there is no anchor among them.
 */
export function selectRange(
  m: MachineId,
  row: EntryRow,
  rows: readonly { kind: string; key: string }[],
  from: string | null,
  pane: PaneId,
): void {
  const anchor = selected.pane === pane && selected.machine === m ? selected.anchor : null
  const keyAt = (key: string | null) => (key === null ? -1 : rows.findIndex((r) => r.key === key))
  let start = keyAt(anchor)
  if (start < 0) start = keyAt(from)
  const end = rows.findIndex((r) => r.key === row.key)
  if (start < 0 || end < 0) {
    toggleSelected(m, row, pane)
    return
  }
  const [lo, hi] = start <= end ? [start, end] : [end, start]
  const range = rows.slice(lo, hi + 1).filter((r): r is EntryRow => r.kind === 'entry')
  const keep = rows[start]!.key
  setSelection(m, range, pane)
  selected.anchor = keep
}

export function startSelectMode(m: MachineId, rows: EntryRow[], pane: PaneId): void {
  setSelection(m, rows, pane)
  selected.anchor = rows.at(-1)?.key ?? null
  selected.mode = true
}

/**
 * The selection once `from` on machine `m` became `to` (renamed in the tree): items at or in it
 * are selected under their new paths.
 */
export function retargetSelection(m: MachineId, from: string, to: string): void {
  if (selected.machine !== m) return
  const keys = new Map<string, string>()
  selected.rows = selected.rows.map((r) => {
    const path = movedPath(m, r.path, from, to)
    if (path === null) return r
    const key = pathKey(m, path)
    keys.set(r.key, key)
    return { ...r, path, key, name: baseName(m, path) }
  })
  if (selected.anchor !== null) selected.anchor = keys.get(selected.anchor) ?? selected.anchor
}

/**
 * Why the last action on the selection failed, shown by the selection bar (also for one run
 * from a selected row's menu); gone with the next action or another selection.
 */
export const actionError = ref<string | null>(null)
watch(
  () => selected.rows,
  () => (actionError.value = null),
)

/** Runs `action`; the core's reason it failed shows on the selection bar. */
export async function runAction(action: RowAction, rows: EntryRow[], ctx: RowContext): Promise<void> {
  actionError.value = null
  try {
    await action.run(rows, ctx)
  } catch (e) {
    if (e instanceof ApiError) actionError.value = e.message
    else if (!(e instanceof Unreachable)) console.error(e)
  }
}

// The selection is of one list, one machine, one root and one sign-in: its list moving or going,
// signing out or locking ends it.
onPaneLeft(clearSelectionIn)

export interface DropTarget {
  machine: MachineId
  folder: string
}

export interface DropHandler {
  accepts(e: DragEvent): boolean
  /**
   * What dropping on `target` would do, for the pointer to say; `null` when it cannot be dropped
   * there. Without it anything accepted can be, and the browser chooses the pointer.
   */
  effect?(target: DropTarget, e: DragEvent): 'move' | 'copy' | null
  drop(target: DropTarget, e: DragEvent): void
}

const dropHandlers = shallowReactive<DropHandler[]>([])

/** Lets `handler` take what is dropped on a folder of the tree; returns how to stop. */
export function onDropOnFolder(handler: DropHandler): () => void {
  dropHandlers.push(handler)
  return () => {
    const at = dropHandlers.indexOf(handler)
    if (at >= 0) dropHandlers.splice(at, 1)
  }
}

export function dropHandlerFor(e: DragEvent): DropHandler | null {
  return dropHandlers.find((h) => h.accepts(e)) ?? null
}

/** `machine`: the one the rows are on. */
export type RowDragHandler = (rows: EntryRow[], e: DragEvent, machine: MachineId) => void

const dragHandlers = shallowReactive<RowDragHandler[]>([])

/** Calls `handler` as rows of the tree start being dragged; returns how to stop. */
export function onRowDrag(handler: RowDragHandler): () => void {
  dragHandlers.push(handler)
  return () => {
    const at = dragHandlers.indexOf(handler)
    if (at >= 0) dragHandlers.splice(at, 1)
  }
}

/** Whether anything takes rows dragged: rows can be dragged only then. */
export function rowsDraggable(): boolean {
  return dragHandlers.length > 0
}

export function startRowDrag(rows: EntryRow[], e: DragEvent, machine: MachineId): void {
  for (const h of [...dragHandlers]) h(rows, e, machine)
}

type ConfirmWorkFolders = (m: MachineId, paths: string[]) => Promise<boolean>

const alwaysYes: ConfirmWorkFolders = async () => true
let confirmer: ConfirmWorkFolders = alwaysYes

/**
 * Whether `paths` on machine `m` may be renamed or deleted: asked first about a folder an agent
 * works in. Until a part provides the question, always yes.
 */
export function confirmWorkFolders(m: MachineId, paths: string[]): Promise<boolean> {
  return confirmer(m, paths)
}

export function provideConfirmWorkFolders(fn: ConfirmWorkFolders): void {
  confirmer = fn
}
