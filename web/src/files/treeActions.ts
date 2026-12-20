// What the files panel's tree offers on its items (PRD-38 I19): the actions of a row's menu and of
// the selection bar, the buttons at the panel's top, the items selected, and dragging rows and
// dropping on folders. Each part of PRD-38 registers its own here; the menu, the bar and the top
// buttons are drawn from what is registered, so a part adds its items without changing them.
import { computed, reactive, shallowReactive, watch, type Ref } from 'vue'
import type { MachineId } from '../api'
import { filesManage } from './manage'
import { panelReady, panelState } from './panel'
import { pathKey } from './path'
import { treeState, type TreeRow } from './tree'

export type EntryRow = TreeRow & { kind: 'entry' }

export interface RowContext {
  machine: MachineId
  where: 'menu' | 'bar'
  /** Whether items can be put in this folder (upload, new, paste): those items show only then. */
  canPutInto(folder: EntryRow | { path: string; root: true }): boolean
}

export interface RowAction {
  id: string
  /** Given the rows it is for when shown for some (a folder's Download says "as zip"). */
  label: (rows?: EntryRow[]) => string
  /**
   * Smallest first: Rename 10, Copy 20, Cut 30, Paste 40, Download 50, Delete 60, Upload here 70,
   * New folder here 80, Set as root 90, Select 100.
   */
  order: number
  /** Also on the selection bar (several items selected). */
  bar?: boolean
  /** Changes files: not offered on a protected item, by an older remote Hub, or offline. */
  mutates: boolean
  when(row: EntryRow, ctx: RowContext): boolean
  run(rows: EntryRow[], ctx: RowContext): void | Promise<void>
  /** An address that downloads the rows: the item is then a link and `run` is not called. */
  href?(rows: EntryRow[], ctx: RowContext): string | undefined
}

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

/** Every action registered, by `order`. */
export function registeredRowActions(): readonly RowAction[] {
  return rowActions
}

/**
 * Whether items can be put in `folder` of machine `m`: the root as its page says, a folder as its
 * entry says (`inside`). An older remote Hub says neither, and changes nothing anyway.
 */
function canPutInto(m: MachineId, folder: EntryRow | { path: string; root: true }): boolean {
  if ('root' in folder) {
    const state = treeState.machine === m ? treeState.folders.get(pathKey(m, folder.path)) : null
    return state?.status !== 'ready' || state.lock !== 'inside'
  }
  return folder.inside !== true
}

export function contextOf(m: MachineId, where: 'menu' | 'bar'): RowContext {
  return { machine: m, where, canPutInto: (folder) => canPutInto(m, folder) }
}

/** Whether `action` is offered on `row`. */
export function offered(action: RowAction, row: EntryRow, ctx: RowContext): boolean {
  if (action.mutates && (row.lock !== null || filesManage(ctx.machine) !== 'ok')) return false
  return action.when(row, ctx)
}

/** The actions of the selection bar for `rows`: those on it that are offered on every one. */
export function barActionsFor(rows: EntryRow[], ctx: RowContext): RowAction[] {
  if (rows.length === 0) return []
  return rowActions.filter((a) => a.bar === true && rows.every((r) => offered(a, r, ctx)))
}

/** The actions of a row's menu for `rows`: one row's own, or for several those of the bar. */
export function menuActionsFor(rows: EntryRow[], ctx: RowContext): RowAction[] {
  if (rows.length === 1) return rowActions.filter((a) => offered(a, rows[0]!, ctx))
  return barActionsFor(rows, ctx)
}

/** The root the panel shows on machine `m`; `null` when it shows another machine. */
export function rootOf(m: MachineId): string | null {
  const loc = panelState.location
  return loc && loc.machine === m ? loc.root : null
}

export interface TopActionItem {
  id: string
  label: () => string
  run(ctx: { machine: MachineId; root: string }): void
}

export interface TopAction {
  id: string
  label: () => string
  icon: string
  order: number
  mutates: boolean
  run(ctx: { machine: MachineId; root: string }): void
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

/** Every top button registered, by `order`. */
export function registeredTopActions(): readonly TopAction[] {
  return topActions
}

// The items selected, all of one machine, in the order they were selected. `anchor`: the row a
// Shift+click selects from. `mode`: touch's selection mode, where a tap ticks a row.
const selected = reactive({
  machine: null as MachineId | null,
  rows: [] as EntryRow[],
  anchor: null as string | null,
  mode: false,
})

/** The paths selected on machine `m`, in the order they were selected. */
export function selection(m: MachineId): Ref<string[]> {
  return computed(() => (selected.machine === m ? selected.rows.map((r) => r.path) : []))
}

/** The rows selected on machine `m`. */
export function selectedRows(m: MachineId): EntryRow[] {
  return selected.machine === m ? selected.rows : []
}

/** Whether touch's selection mode is on. */
export function selectMode(): boolean {
  return selected.mode
}

export function clearSelection(): void {
  selected.machine = null
  selected.rows = []
  selected.anchor = null
  selected.mode = false
}

/** Makes `rows` of machine `m` the selection. */
export function setSelection(m: MachineId, rows: EntryRow[]): void {
  if (rows.length === 0) {
    clearSelection()
    return
  }
  selected.machine = m
  selected.rows = rows
}

/** Adds `row` of machine `m` to the selection, or takes it out; it is the anchor then. */
export function toggleSelected(m: MachineId, row: EntryRow): void {
  const now = selectedRows(m)
  const next = now.some((r) => r.key === row.key)
    ? now.filter((r) => r.key !== row.key)
    : [...now, row]
  const mode = selected.mode
  setSelection(m, next)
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
): void {
  const anchor = selected.machine === m ? selected.anchor : null
  const keyAt = (key: string | null) => (key === null ? -1 : rows.findIndex((r) => r.key === key))
  let start = keyAt(anchor)
  if (start < 0) start = keyAt(from)
  const end = rows.findIndex((r) => r.key === row.key)
  if (start < 0 || end < 0) {
    toggleSelected(m, row)
    return
  }
  const [lo, hi] = start <= end ? [start, end] : [end, start]
  const range = rows.slice(lo, hi + 1).filter((r): r is EntryRow => r.kind === 'entry')
  const keep = rows[start]!.key
  setSelection(m, range)
  selected.anchor = keep
}

/** Starts touch's selection mode with `rows` of machine `m` ticked. */
export function startSelectMode(m: MachineId, rows: EntryRow[]): void {
  setSelection(m, rows)
  selected.anchor = rows.at(-1)?.key ?? null
  selected.mode = true
}

// The selection is of one machine and one sign-in: another machine, signing out or locking ends it.
watch(
  () => [panelState.location?.machine ?? null, panelReady()] as const,
  ([m, ready]) => {
    if (selected.machine !== null && (m !== selected.machine || !ready)) clearSelection()
  },
)

export interface DropTarget {
  machine: MachineId
  folder: string
}

export interface DropHandler {
  accepts(e: DragEvent): boolean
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

/** The first handler that takes what `e` drags; `null` for none. */
export function dropHandlerFor(e: DragEvent): DropHandler | null {
  return dropHandlers.find((h) => h.accepts(e)) ?? null
}

export type RowDragHandler = (rows: EntryRow[], e: DragEvent) => void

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

/** Tells every handler that `rows` are being dragged. */
export function startRowDrag(rows: EntryRow[], e: DragEvent): void {
  for (const h of [...dragHandlers]) h(rows, e)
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
