import type { MachineId } from '../api'
import ForeverConfirm from '../components/files/ForeverConfirm.vue'
import SelectionBar from '../components/files/SelectionBar.vue'
import { machineReady } from '../machines'
import { terminalsOf } from '../terminals'
import { texts } from '../texts'
import { touchPrimary } from '../touch'
import { openNewConversation } from '../ui'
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
addPanelFooter('forever-confirm', 90, ForeverConfirm, 'area')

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
  when: (row, ctx) =>
    filesManage(ctx.machine) === 'ok' || !partOfSeveral(ctx.machine, row, ctx.pane),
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

registerRowAction({
  id: 'new-folder-here',
  label: () => texts.newFolderHere,
  order: 80,
  mutates: false,
  when: (row, ctx) => row.dir && filesManage(ctx.machine) === 'ok' && ctx.canPutInto(row),
  run: (rows, ctx) => startNewFolder(ctx.machine, rows[0]!.path, false, ctx.pane),
})

registerRowAction({
  id: 'open-terminal',
  label: () => texts.openTerminalHere,
  order: 85,
  mutates: false,
  when: (row, { machine }) => row.dir && machineReady(machine) && terminalsOf(machine).supported,
  run: (rows, { machine }) =>
    openNewConversation({ cwd: rows[0]!.path, machine, terminal: true }),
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
