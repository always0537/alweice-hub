// Cut, copy and paste in the files panel's tree (PRD-38 C6b), registered on the tree's extension
// point; App imports it once.
import { ApiError, type MachineId, Unreachable } from '../api'
import PasteProgress from '../components/files/PasteProgress.vue'
import WorkFoldersAsk from '../components/files/WorkFoldersAsk.vue'
import { texts } from '../texts'
import { clipboard, setClipboard } from './clipboard'
import { addPanelFooter } from './footer'
import { filesManage } from './manage'
import { notify } from './notice'
import { isUnder, panelState } from './panel'
import { startPaste } from './pasteResults'
import { baseName } from './path'
import {
  clearSelection,
  confirmWorkFolders,
  onDropOnFolder,
  onRowDrag,
  registerRowAction,
  type EntryRow,
  type RowContext,
} from './treeActions'
// Provides the question about a chat's working folder, also asked by S6a's Delete and Rename:
// imported here so it is provided before any of them runs.
import './workFolders'

addPanelFooter('paste', 20, PasteProgress)
// With the panel's bottom, which shows also while Recently deleted hides the tree.
addPanelFooter('work-folders-ask', 95, WorkFoldersAsk)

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
  // An item inside a folder also chosen goes with that folder: sent on its own as well, it would
  // land in `dest` twice.
  const paths = chosen.filter((p) => !chosen.some((q) => isUnder(m, p, q)))
  if (paths.length === 0) return false
  if (op === 'move' && !(await confirmWorkFolders(m, paths))) return false
  try {
    await startPaste(m, op, paths, dest)
    return true
  } catch (e) {
    let error: { code: string; message: string }
    if (e instanceof ApiError) error = { code: e.code, message: e.message }
    else if (e instanceof Unreachable) {
      error = { code: 'MACHINE_UNREACHABLE', message: texts.cantReachShort }
    } else throw e
    notify({
      action: op === 'move' ? 'Moved' : 'Copied',
      items: paths.map((p) => ({ name: baseName(m, p), error })),
    })
    return false
  }
}

async function paste(m: MachineId, dest: string) {
  const clip = clipboard.value
  if (clip?.machine !== m) return
  const started = await sendItems(m, clip.op, clip.paths, dest)
  // What was cut is pasted once; what was copied can be pasted again.
  if (started && clip.op === 'move' && clipboard.value === clip) setClipboard(null)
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
    clipboard.value?.machine === ctx.machine &&
    ctx.canPutInto(row),
  run: (rows, ctx) => paste(ctx.machine, rows[0]!.path),
})

/**
 * Rows dragged in the tree carry their own type, so a drop knows them from files dragged in from
 * the computer (`Files`, taken by the upload).
 */
const DRAGGED = 'application/x-alweice-paths'

// The tree drags rows of the panel's machine.
onRowDrag((rows, e) => {
  const machine = panelState.location?.machine
  if (!e.dataTransfer || rows.length === 0 || !machine) return
  e.dataTransfer.setData(DRAGGED, JSON.stringify({ machine, paths: rows.map((r) => r.path) }))
  e.dataTransfer.effectAllowed = 'copyMove'
})

onDropOnFolder({
  // While dragging, the browser gives the types only; what was dragged is read on the drop.
  accepts: (e) => [...(e.dataTransfer?.types ?? [])].includes(DRAGGED),
  drop: (target, e) => {
    let dragged: { machine?: unknown; paths?: unknown }
    try {
      dragged = JSON.parse(e.dataTransfer?.getData(DRAGGED) ?? '') as typeof dragged
    } catch {
      return
    }
    const paths = dragged.paths
    if (dragged.machine !== target.machine || !Array.isArray(paths)) return
    if (!paths.every((p): p is string => typeof p === 'string')) return
    // Moved by default, copied with Ctrl (PRD-38 decision 9).
    void sendItems(target.machine, e.ctrlKey ? 'copy' : 'move', paths, target.folder)
  },
})
