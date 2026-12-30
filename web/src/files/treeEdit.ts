import { reactive } from 'vue'
import { ApiError, type MachineId, Unreachable } from '../api'
import { texts } from '../texts'
import { mkdir, rename, retargetPath } from './manage'
import { onPaneLeft, type PaneId, paneOf, toggleExpanded } from './panes'
import { parentOf, pathKey } from './path'
import { refreshFolder } from './tree'
import { confirmWorkFolders, retargetSelection, type EntryRow } from './treeActions'

export type TreeEdit = { pane: PaneId; machine: MachineId; error: string | null } & (
  | { kind: 'new'; folder: string; root: boolean }
  | { kind: 'rename'; path: string; name: string }
)

export const treeEdit = reactive({
  edit: null as TreeEdit | null,
  busy: false,
  focus: null as { pane: PaneId; machine: MachineId; path: string | null } | null,
})

onPaneLeft((pane) => {
  if (treeEdit.edit?.pane === pane) {
    treeEdit.edit = null
    treeEdit.busy = false
  }
  if (treeEdit.focus?.pane === pane) treeEdit.focus = null
})

export function startNewFolder(m: MachineId, folder: string, root: boolean, pane: PaneId): void {
  treeEdit.edit = { kind: 'new', pane, machine: m, folder, root, error: null }
  treeEdit.busy = false
  const list = paneOf(pane)
  if (root || !list?.location) return
  const open = list.location.expanded.some((e) => pathKey(m, e) === pathKey(m, folder))
  if (!open) toggleExpanded(list, folder)
}

export function startRename(m: MachineId, row: EntryRow, pane: PaneId): void {
  treeEdit.edit = { kind: 'rename', pane, machine: m, path: row.path, name: row.name, error: null }
  treeEdit.busy = false
}

export function cancelEdit(): void {
  const e = treeEdit.edit
  if (!e || treeEdit.busy) return
  treeEdit.edit = null
  treeEdit.busy = false
  const path = e.kind === 'rename' ? e.path : e.root ? null : e.folder
  treeEdit.focus = { pane: e.pane, machine: e.machine, path }
}

function failed(e: unknown): void {
  const edit = treeEdit.edit
  if (e instanceof ApiError) {
    if (edit) edit.error = e.message
  } else if (e instanceof Unreachable) {
    if (edit) edit.error = texts.cantReachShort
  } else {
    console.error(e)
  }
}

export async function submitEdit(name: string): Promise<void> {
  const edit = treeEdit.edit
  if (!edit || treeEdit.busy) return
  const m = edit.machine
  if (edit.kind === 'rename' && name === edit.name) {
    cancelEdit()
    return
  }
  treeEdit.busy = true
  try {
    if (edit.kind === 'new') {
      const path = await mkdir(m, edit.folder, name)
      if (treeEdit.edit === edit) {
        treeEdit.edit = null
        treeEdit.focus = { pane: edit.pane, machine: m, path }
      }
      await refreshFolder(m, edit.folder)
      return
    }
    if (!(await confirmWorkFolders(m, [edit.path]))) {
      treeEdit.busy = false
      if (treeEdit.edit === edit) cancelEdit()
      return
    }
    if (treeEdit.edit !== edit) return
    const path = await rename(m, edit.path, name)
    if (treeEdit.edit === edit) {
      treeEdit.edit = null
      treeEdit.focus = { pane: edit.pane, machine: m, path }
    }
    retargetSelection(m, edit.path, path)
    await retargetPath(m, edit.path, path)
    const parent = parentOf(m, path)
    if (parent !== null) await refreshFolder(m, parent)
  } catch (e) {
    if (treeEdit.edit === edit) failed(e)
  } finally {
    if (treeEdit.edit === edit || treeEdit.edit === null) treeEdit.busy = false
  }
}
