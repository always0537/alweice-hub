// A name typed in the tree (PRD-38 C6a): a new folder, in a row of its own at the top of the folder
// it goes in, or an item renamed in its own row. The core judges the name; what it says is shown
// beside the field, which stays open to try again. Where the focus goes after is said in `focus`,
// which the tree takes once that row is there.
import { reactive } from 'vue'
import { ApiError, type MachineId, Unreachable } from '../api'
import { texts } from '../texts'
import { mkdir, rename, retargetPath } from './manage'
import { onPaneLeft, type PaneId, paneOf, toggleExpanded } from './panes'
import { parentOf, pathKey } from './path'
import { refreshFolder } from './tree'
import { confirmWorkFolders, retargetSelection, type EntryRow } from './treeActions'

/** `pane`: the list it was opened in, the only one that shows the field. */
export type TreeEdit = { pane: PaneId; machine: MachineId; error: string | null } & (
  | { kind: 'new'; folder: string; root: boolean }
  | { kind: 'rename'; path: string; name: string }
)

export const treeEdit = reactive({
  edit: null as TreeEdit | null,
  /** A request on its way: Enter does nothing more meanwhile. */
  busy: false,
  /** The row to give the focus to once it shows; `path` `null`: the row the tree had it on. */
  focus: null as { pane: PaneId; machine: MachineId; path: string | null } | null,
})

// The field goes with the place it was opened in.
onPaneLeft((pane) => {
  if (treeEdit.edit?.pane === pane) {
    treeEdit.edit = null
    treeEdit.busy = false
  }
  if (treeEdit.focus?.pane === pane) treeEdit.focus = null
})

/**
 * Asks in list `pane` for the name of a new folder in `folder` of machine `m` (`root`: that list's
 * root).
 */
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

/** Closes the field; the focus goes back to its row (a new folder's: the folder's). */
export function cancelEdit(): void {
  const e = treeEdit.edit
  // Sent already: it happens whatever is pressed now, and the tree has to follow it.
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
      // An empty name goes too: the core says why it is not one.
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
    // The list may have moved meanwhile; what was renamed is followed all the same.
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
