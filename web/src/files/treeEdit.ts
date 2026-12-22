// A name typed in the tree (PRD-38 C6a): a new folder, in a row of its own at the top of the folder
// it goes in, or an item renamed in its own row. The core judges the name; what it says is shown
// beside the field, which stays open to try again. Where the focus goes after is said in `focus`,
// which the tree takes once that row is there.
import { reactive, watch } from 'vue'
import { ApiError, type MachineId, Unreachable } from '../api'
import { texts } from '../texts'
import { mkdir, rename, retargetPath } from './manage'
import { panelReady } from './panel'
import { panes, toggleExpanded } from './panes'
import { parentOf, pathKey } from './path'
import { refreshFolder } from './tree'
import { confirmWorkFolders, retargetSelection, type EntryRow } from './treeActions'

export type TreeEdit =
  | { kind: 'new'; machine: MachineId; folder: string; root: boolean; error: string | null }
  | { kind: 'rename'; machine: MachineId; path: string; name: string; error: string | null }

export const treeEdit = reactive({
  edit: null as TreeEdit | null,
  /** A request on its way: Enter does nothing more meanwhile. */
  busy: false,
  /** The row to give the focus to once it shows; `path` `null`: the row the tree had it on. */
  focus: null as { machine: MachineId; path: string | null } | null,
})

// The panel moved to another machine or root, or the workspace closed: the field goes with
// what it was opened in.
watch(
  () => {
    const loc = panes.main.location
    return loc && panelReady() ? pathKey(loc.machine, loc.root) : null
  },
  () => {
    treeEdit.edit = null
    treeEdit.busy = false
    treeEdit.focus = null
  },
)

/** Asks for the name of a new folder in `folder` of machine `m` (`root`: the panel's root). */
export function startNewFolder(m: MachineId, folder: string, root: boolean): void {
  treeEdit.edit = { kind: 'new', machine: m, folder, root, error: null }
  treeEdit.busy = false
  const loc = panes.main.location
  if (root || !loc) return
  if (!loc.expanded.some((e) => pathKey(m, e) === pathKey(m, folder))) toggleExpanded(panes.main, folder)
}

export function startRename(m: MachineId, row: EntryRow): void {
  treeEdit.edit = { kind: 'rename', machine: m, path: row.path, name: row.name, error: null }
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
  treeEdit.focus = { machine: e.machine, path }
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
        treeEdit.focus = { machine: m, path }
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
    // The panel may have moved meanwhile; what was renamed is followed all the same.
    if (treeEdit.edit === edit) {
      treeEdit.edit = null
      treeEdit.focus = { machine: m, path }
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
