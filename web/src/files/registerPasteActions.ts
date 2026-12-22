// Cut, copy and paste in the files panel's tree (PRD-38 C6b), registered on the tree's extension
// point; App imports it once. What was cut or copied on another machine is pasted as a transfer
// between the two (PRD-39 S7).
import { ApiError, type MachineId, Unreachable } from '../api'
import PasteProgress from '../components/files/PasteProgress.vue'
import WorkFoldersAsk from '../components/files/WorkFoldersAsk.vue'
import { machineOf } from '../machines'
import { texts } from '../texts'
import { type Clip, clipboard, setClipboard } from './clipboard'
import { type Dragged, dragSource, endDragging, startDragging } from './dragging'
import { addPanelFooter } from './footer'
import { filesManage } from './manage'
import { notify } from './notice'
import { outermost } from './panel'
import { startPaste } from './pasteResults'
import { baseName } from './path'
import { filesTransfer, nameOf, planAndStart } from './transfers'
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
// Provides the question about a chat's working folder, also asked by S6a's Delete and Rename:
// imported here so it is provided before any of them runs.
import './workFolders'

addPanelFooter('paste', 20, PasteProgress, 'area')
// With the panel's bottom, which shows also while Recently deleted hides the tree.
addPanelFooter('work-folders-ask', 95, WorkFoldersAsk, 'area')

function keep(op: 'copy' | 'move', rows: EntryRow[], ctx: RowContext) {
  setClipboard({ machine: ctx.machine, op, paths: rows.map((r) => r.path) })
  clearSelection()
}

/**
 * Starts copying or moving `chosen` into `dest` on machine `m`, asking first about a chat's
 * working folder for a move; whether the job started. Why it did not is the notice's.
 */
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

/** Says in the notice that `paths` of machine `m` were not copied or moved, and why. */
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

/**
 * Copies or moves `chosen` of machine `from` into `dest` on machine `to`, the transfer asking
 * first all it needs; whether it started. Why it did not is the notice's, or the page's top.
 */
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

/**
 * Whether what was cut or copied can be pasted on machine `m`: of `m` itself, or of another
 * machine when both can be ends of a transfer.
 */
function canPasteOn(m: MachineId): boolean {
  const clip = clipboard.value
  if (!clip) return false
  if (clip.machine === m) return true
  return filesTransfer(clip.machine) === 'ok' && filesTransfer(m) === 'ok'
}

/** What was cut and is being pasted, which can take a while to start: not pasted twice meanwhile. */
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
    // What was cut is pasted once; what was copied can be pasted again.
    if (started && clip.op === 'move' && clipboard.value === clip) setClipboard(null)
  } finally {
    if (moving === clip) moving = null
  }
}

registerRowAction({
  id: 'copy',
  label: () => texts.copy,
  order: 20,
  bar: true,
  mutates: false,
  when: (_row, ctx) => filesManage(ctx.machine) === 'ok',
  run: (rows, ctx) => keep('copy', rows, ctx),
})

registerRowAction({
  id: 'cut',
  label: () => texts.cut,
  order: 30,
  bar: true,
  mutates: true,
  when: () => true,
  run: (rows, ctx) => keep('move', rows, ctx),
})

// Not `mutates`: that hides it on a protected folder, and the folders above Hub's own folder are
// protected yet take items. Whether this one does is `canPutInto`; whether the machine can change
// files is asked here instead.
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

// Also when the machine it was cut or copied on cannot send it now: pressed, it says why.
registerTopAction({
  id: 'paste-root',
  label: () => texts.paste,
  icon: 'paste',
  order: 30,
  mutates: true,
  when: () => clipboard.value !== null,
  run: ({ machine, root }) => void paste(machine, root),
})

/**
 * Rows dragged in the tree carry their own type, so a drop knows them from files dragged in from
 * the computer (`Files`, taken by the upload).
 */
const DRAGGED = 'application/x-alweice-paths'

onRowDrag((rows, e, machine) => {
  if (!e.dataTransfer || rows.length === 0) return
  const dragged = { machine, paths: rows.map((r) => r.path) }
  e.dataTransfer.setData(DRAGGED, JSON.stringify(dragged))
  e.dataTransfer.effectAllowed = 'copyMove'
  startDragging(dragged)
})

/** What was dragged, as dropped; `null` when it is not as this page writes it. */
function draggedIn(e: DragEvent): Dragged | null {
  let data: unknown
  try {
    data = JSON.parse(e.dataTransfer?.getData(DRAGGED) ?? '')
  } catch {
    return null
  }
  const { machine, paths } = (data ?? {}) as { machine?: unknown; paths?: unknown }
  if (typeof machine !== 'string' || !Array.isArray(paths)) return null
  return paths.every((p): p is string => typeof p === 'string') ? { machine, paths } : null
}

/** The one of `machines` that cannot be an end of a transfer now; `undefined` when all can. */
const cannotTransfer = (...machines: MachineId[]) =>
  machines.find((m) => filesTransfer(m) !== 'ok')

/** Why machine `m` cannot be an end of a transfer now. */
function transferError(m: MachineId): ApiError {
  if (filesTransfer(m) === 'offline') {
    return new ApiError(0, 'MACHINE_UNAVAILABLE', texts.filesOffline(nameOf(m)))
  }
  const version = machineOf(m)?.remoteVersion ?? texts.versionUnknown
  return new ApiError(0, 'MACHINE_OUTDATED', texts.transferOutdated(nameOf(m), version))
}

// On its own machine moved, or copied with Ctrl (PRD-38 decision 9); to another machine always
// copied (PRD-43 decision 33).
onDropOnFolder({
  accepts: (e) => [...(e.dataTransfer?.types ?? [])].includes(DRAGGED),
  effect: ({ machine }, e) => {
    const from = dragSource()?.machine
    // From another window, which machine's is not known before the drop: anything goes until then.
    if (from === undefined || from === machine) return e.ctrlKey ? 'copy' : 'move'
    return cannotTransfer(from, machine) === undefined ? 'copy' : null
  },
  drop: ({ machine: to, folder }, e) => {
    endDragging()
    const dragged = draggedIn(e)
    if (dragged === null || dragged.paths.length === 0) return
    const { machine: from, paths } = dragged
    if (from === to) {
      void sendItems(to, e.ctrlKey ? 'copy' : 'move', paths, folder)
      return
    }
    const cannot = cannotTransfer(from, to)
    if (cannot === undefined) void sendAcross('copy', from, paths, to, folder)
    else notifyFailed(from, 'copy', paths, transferError(cannot))
  },
})
