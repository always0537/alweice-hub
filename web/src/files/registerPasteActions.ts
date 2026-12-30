import { ApiError, type MachineId, Unreachable } from '../api'
import PasteProgress from '../components/files/PasteProgress.vue'
import WorkFoldersAsk from '../components/files/WorkFoldersAsk.vue'
import { texts } from '../texts'
import { type Clip, clipboard, setClipboard } from './clipboard'
import {
  carriesRows,
  type Dragged,
  dragSource,
  droppedRows,
  endDragging,
  ROWS_TYPE,
  startDragging,
} from './dragging'
import { addPanelFooter } from './footer'
import { filesManage } from './manage'
import { notify } from './notice'
import { outermost } from './panel'
import { startPaste } from './pasteResults'
import { baseName } from './path'
import { filesTransfer, noTransferText, planAndStart } from './transfers'
import {
  clearSelection,
  confirmWorkFolders,
  onDropOnFolder,
  onRowDrag,
  registerRowAction,
  registerTopAction,
  type EntryRow,
  type RowContext,
} from './treeActions'
import './workFolders'

addPanelFooter('paste', 20, PasteProgress, 'area')
addPanelFooter('work-folders-ask', 95, WorkFoldersAsk, 'area')

function keep(op: 'copy' | 'move', rows: EntryRow[], ctx: RowContext) {
  setClipboard({ machine: ctx.machine, op, paths: rows.map((r) => r.path) })
  clearSelection()
}

export async function sendItems(
  m: MachineId,
  op: 'copy' | 'move',
  chosen: string[],
  dest: string,
): Promise<boolean> {
  const paths = outermost(m, chosen)
  if (paths.length === 0) return false
  if (op === 'move' && !(await confirmWorkFolders(m, paths))) return false
  try {
    await startPaste(m, op, paths, dest)
    return true
  } catch (e) {
    notifyFailed(m, op, paths, e)
    return false
  }
}

function notifyFailed(m: MachineId, op: 'copy' | 'move', paths: string[], e: unknown) {
  let error: { code: string; message: string }
  if (e instanceof ApiError) error = { code: e.code, message: e.message }
  else if (e instanceof Unreachable) {
    error = { code: 'MACHINE_UNREACHABLE', message: texts.cantReachShort }
  } else throw e
  notify({
    action: op === 'move' ? 'Moved' : 'Copied',
    items: paths.map((p) => ({ name: baseName(m, p), error })),
  })
}

async function sendAcross(
  op: 'copy' | 'move',
  from: MachineId,
  chosen: string[],
  to: MachineId,
  dest: string,
): Promise<boolean> {
  try {
    return await planAndStart(op, from, chosen, to, dest)
  } catch (e) {
    notifyFailed(from, op, outermost(from, chosen), e)
    return false
  }
}

function canPasteOn(m: MachineId): boolean {
  const clip = clipboard.value
  if (!clip) return false
  if (clip.machine === m) return true
  return filesTransfer(clip.machine) === 'ok' && filesTransfer(m) === 'ok'
}

let moving: Clip | null = null

async function paste(m: MachineId, dest: string) {
  const clip = clipboard.value
  if (!clip || clip === moving) return
  if (clip.op === 'move') moving = clip
  try {
    const started =
      clip.machine === m
        ? await sendItems(m, clip.op, clip.paths, dest)
        : await sendAcross(clip.op, clip.machine, clip.paths, m, dest)
    if (started && clip.op === 'move' && clipboard.value === clip) setClipboard(null)
  } finally {
    if (moving === clip) moving = null
  }
}

registerRowAction({
  id: 'copy',
  label: () => texts.copy,
  icon: 'copy',
  order: 20,
  bar: true,
  mutates: false,
  when: (_row, ctx) => filesManage(ctx.machine) === 'ok',
  run: (rows, ctx) => keep('copy', rows, ctx),
})

registerRowAction({
  id: 'cut',
  label: () => texts.cut,
  icon: 'cut',
  order: 30,
  bar: true,
  mutates: true,
  when: () => true,
  run: (rows, ctx) => keep('move', rows, ctx),
})

registerRowAction({
  id: 'paste',
  label: () => texts.paste,
  order: 40,
  mutates: false,
  when: (row, ctx) =>
    row.dir &&
    filesManage(ctx.machine) === 'ok' &&
    canPasteOn(ctx.machine) &&
    ctx.canPutInto(row),
  run: (rows, ctx) => paste(ctx.machine, rows[0]!.path),
})

registerTopAction({
  id: 'paste-root',
  label: () => texts.paste,
  icon: 'paste',
  order: 30,
  mutates: true,
  when: () => clipboard.value !== null,
  run: ({ machine, root }) => void paste(machine, root),
})

onRowDrag((rows, e, machine) => {
  if (!e.dataTransfer || rows.length === 0) return
  const dragged: Dragged = { machine, paths: rows.map((r) => r.path) }
  const dirs = rows.filter((r) => r.dir).map((r) => r.path)
  if (dirs.length > 0) dragged.dirs = dirs
  e.dataTransfer.setData(ROWS_TYPE, JSON.stringify(dragged))
  e.dataTransfer.effectAllowed = 'copyMove'
  startDragging(dragged)
})

function transferError(...machines: MachineId[]): ApiError | null {
  for (const m of machines) {
    const why = filesTransfer(m)
    if (why === 'ok') continue
    const code = why === 'offline' ? 'MACHINE_UNAVAILABLE' : 'MACHINE_OUTDATED'
    return new ApiError(0, code, noTransferText(m, why))
  }
  return null
}

onDropOnFolder({
  accepts: carriesRows,
  effect: ({ machine }, e) => {
    const from = dragSource()?.machine
    // Rows from another window: a browser gives their data only on the drop.
    if (from === undefined || from === machine) return e.ctrlKey ? 'copy' : 'move'
    return transferError(from, machine) === null ? 'copy' : null
  },
  drop: ({ machine: to, folder }, e) => {
    endDragging()
    const dragged = droppedRows(e)
    if (dragged === null || dragged.paths.length === 0) return
    const { machine: from, paths } = dragged
    if (from === to) {
      void sendItems(to, e.ctrlKey ? 'copy' : 'move', paths, folder)
      return
    }
    const error = transferError(from, to)
    if (error === null) void sendAcross('copy', from, paths, to, folder)
    else notifyFailed(from, 'copy', paths, error)
  },
})
