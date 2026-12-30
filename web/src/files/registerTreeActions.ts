// Registers the tree's own actions (PRD-38 C6a) on its extension point; App imports it once.
// Later parts register theirs the same way, from modules of their own.
import type { MachineId } from '../api'
import ForeverConfirm from '../components/files/ForeverConfirm.vue'
import SelectionBar from '../components/files/SelectionBar.vue'
import { texts } from '../texts'
import { touchPrimary } from '../touch'
import { copyText } from '../useCopy'
import { downloadUrl } from './api'
import { deleteItems } from './deleteItems'
import { addPanelFooter } from './footer'
import { downloadMany, filesManage } from './manage'
import { notify } from './notice'
import { type PaneId, paneOf, setRoot } from './panes'
import { recordRoot } from './roots'
import {
  registerRowAction,
  registerTopAction,
  selectedRows,
  startSelectMode,
  type EntryRow,
} from './treeActions'
import { startNewFolder, startRename } from './treeEdit'

addPanelFooter('selection', 10, SelectionBar, 'pane')
// With the panel's bottom, which shows also while Recently deleted hides the tree: the selection
// bar's Delete can ask it from there.
addPanelFooter('forever-confirm', 90, ForeverConfirm, 'area')

/** Whether an action on `row` is for several items: it is one of a selection of more. */
function partOfSeveral(m: MachineId, row: EntryRow, pane: PaneId): boolean {
  const rows = selectedRows(m, pane)
  return rows.length > 1 && rows.some((r) => r.key === row.key)
}

registerRowAction({
  id: 'rename',
  label: () => texts.rename,
  order: 10,
  mutates: true,
  when: () => true,
  run: (rows, ctx) => startRename(ctx.machine, rows[0]!, ctx.pane),
})

registerRowAction({
  id: 'copy-path',
  label: () => texts.copyPath,
  icon: 'path',
  order: 45,
  bar: true,
  mutates: false,
  when: () => true,
  run: async (rows) => {
    const ok = await copyText(rows.map((r) => r.path).join('\n'))
    const text = ok ? texts.pathsCopied(rows.length) : texts.pathsCopyFailed(rows.length)
    notify({ text, failed: !ok })
  },
})

registerRowAction({
  id: 'download',
  label: (rows) => (rows?.length === 1 && rows[0]!.dir ? texts.downloadZip : texts.download),
  icon: 'download',
  order: 50,
  bar: true,
  mutates: false,
  // Several items go by a code, which an older remote Hub (no `files-manage`) cannot give; one
  // item downloads from its own address, which any Hub with files has.
  when: (row, ctx) =>
    filesManage(ctx.machine) === 'ok' || !partOfSeveral(ctx.machine, row, ctx.pane),
  // One item downloads from its own address, a folder as a zip; several go in one zip by a code.
  href: (rows, ctx) => (rows.length === 1 ? downloadUrl(ctx.machine, rows[0]!.path) : undefined),
  run: (rows, ctx) =>
    downloadMany(
      ctx.machine,
      rows.map((r) => r.path),
    ),
})

registerRowAction({
  id: 'delete',
  label: () => texts.deleteItem,
  icon: 'trash',
  deletes: 'to-trash',
  order: 60,
  bar: true,
  mutates: true,
  when: () => true,
  run: (rows, ctx) =>
    deleteItems(
      ctx.machine,
      rows.map((r) => r.path),
    ),
})

registerRowAction({
  id: 'delete-permanently',
  label: () => texts.deleteForever,
  icon: 'trashX',
  deletes: 'for-good',
  order: 65,
  bar: true,
  mutates: true,
  when: () => true,
  run: (rows, ctx) =>
    deleteItems(
      ctx.machine,
      rows.map((r) => r.path),
      true,
    ),
})

// Not `mutates`: that hides it on a protected folder, and the folders above Hub's own folder are
// protected yet take new items. Whether this one does is its `inside`; whether the machine can
// change files is asked here instead.
registerRowAction({
  id: 'new-folder-here',
  label: () => texts.newFolderHere,
  order: 80,
  mutates: false,
  when: (row, ctx) => row.dir && filesManage(ctx.machine) === 'ok' && ctx.canPutInto(row),
  run: (rows, ctx) => startNewFolder(ctx.machine, rows[0]!.path, false, ctx.pane),
})

registerRowAction({
  id: 'set-root',
  label: () => texts.setAsRoot,
  order: 90,
  mutates: false,
  when: (row) => row.dir,
  run: (rows, ctx) => {
    const pane = paneOf(ctx.pane)
    if (!pane) return
    setRoot(pane, rows[0]!.path)
    void recordRoot(ctx.machine, rows[0]!.path)
  },
})

// Touch has no Ctrl or Shift: selecting starts from a row's menu.
registerRowAction({
  id: 'select',
  label: () => texts.select,
  order: 100,
  mutates: false,
  when: () => touchPrimary(),
  run: (rows, ctx) => startSelectMode(ctx.machine, rows, ctx.pane),
})

registerTopAction({
  id: 'new-folder',
  label: () => texts.newFolder,
  icon: 'folderPlus',
  order: 20,
  mutates: true,
  run: ({ machine, root, pane }) => startNewFolder(machine, root, true, pane),
})
