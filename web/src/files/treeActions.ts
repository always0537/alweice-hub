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
  canPutInto(folder: EntryRow | { path: string; root: true }): boolean
}

interface AnyRowAction {
  id: string
  label: (rows?: EntryRow[]) => string
  order: number
  deletes?: 'to-trash' | 'for-good'
  mutates: boolean
  when(row: EntryRow, ctx: RowContext): boolean
  run(rows: EntryRow[], ctx: RowContext): void | Promise<void>
  href?(rows: EntryRow[], ctx: RowContext): string | undefined
}

export type BarAction = AnyRowAction & { bar: true; icon: IconName }

export type RowAction = BarAction | (AnyRowAction & { bar?: false; icon?: IconName })

const rowActions = shallowReactive<RowAction[]>([])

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

export function barActionsFor(rows: EntryRow[], ctx: RowContext): BarAction[] {
  if (rows.length === 0) return []
  return rowActions
    .filter((a) => a.bar === true)
    .filter((a) => rows.every((r) => offered(a, r, ctx)))
}

export function menuActionsFor(rows: EntryRow[], ctx: RowContext): RowAction[] {
  if (rows.length === 1) return rowActions.filter((a) => offered(a, rows[0]!, ctx))
  return barActionsFor(rows, ctx)
}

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
  when?(ctx: TopContext): boolean
  run(ctx: TopContext): void
  more?: () => TopActionItem[]
}

const topActions = shallowReactive<TopAction[]>([])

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

const selected = reactive({
  pane: null as PaneId | null,
  machine: null as MachineId | null,
  rows: [] as EntryRow[],
  anchor: null as string | null,
  mode: false,
})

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

export function toggleSelected(m: MachineId, row: EntryRow, pane: PaneId): void {
  const now = selectedRows(m, pane)
  const next = now.some((r) => r.key === row.key)
    ? now.filter((r) => r.key !== row.key)
    : [...now, row]
  const mode = selectMode(pane)
  setSelection(m, next, pane)
  selected.mode = mode && next.length > 0
  selected.anchor = next.length > 0 ? row.key : null
}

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

export const actionError = ref<string | null>(null)
watch(
  () => selected.rows,
  () => (actionError.value = null),
)

export async function runAction(action: RowAction, rows: EntryRow[], ctx: RowContext): Promise<void> {
  actionError.value = null
  try {
    await action.run(rows, ctx)
  } catch (e) {
    if (e instanceof ApiError) actionError.value = e.message
    else if (!(e instanceof Unreachable)) console.error(e)
  }
}

onPaneLeft(clearSelectionIn)

export interface DropTarget {
  machine: MachineId
  folder: string
}

export interface DropHandler {
  accepts(e: DragEvent): boolean
  effect?(target: DropTarget, e: DragEvent): 'move' | 'copy' | null
  drop(target: DropTarget, e: DragEvent): void
}

const dropHandlers = shallowReactive<DropHandler[]>([])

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

export type RowDragHandler = (rows: EntryRow[], e: DragEvent, machine: MachineId) => void

const dragHandlers = shallowReactive<RowDragHandler[]>([])

export function onRowDrag(handler: RowDragHandler): () => void {
  dragHandlers.push(handler)
  return () => {
    const at = dragHandlers.indexOf(handler)
    if (at >= 0) dragHandlers.splice(at, 1)
  }
}

export function rowsDraggable(): boolean {
  return dragHandlers.length > 0
}

export function startRowDrag(rows: EntryRow[], e: DragEvent, machine: MachineId): void {
  for (const h of [...dragHandlers]) h(rows, e, machine)
}

type ConfirmWorkFolders = (m: MachineId, paths: string[]) => Promise<boolean>

const alwaysYes: ConfirmWorkFolders = async () => true
let confirmer: ConfirmWorkFolders = alwaysYes

export function confirmWorkFolders(m: MachineId, paths: string[]): Promise<boolean> {
  return confirmer(m, paths)
}

export function provideConfirmWorkFolders(fn: ConfirmWorkFolders): void {
  confirmer = fn
}
