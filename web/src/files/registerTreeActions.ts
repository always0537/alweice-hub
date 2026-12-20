// Registers the tree's own actions (PRD-38 C6a) on its extension point; App imports it once.
// Later parts register theirs the same way, from modules of their own.
import SelectionBar from '../components/files/SelectionBar.vue'
import { texts } from '../texts'
import { touchPrimary } from '../touch'
import { downloadUrl } from './api'
import { addPanelFooter } from './footer'
import { downloadMany } from './manage'
import { setRoot } from './panel'
import { registerRowAction, startSelectMode } from './treeActions'

addPanelFooter('selection', 10, SelectionBar)

registerRowAction({
  id: 'download',
  label: (rows) => (rows?.length === 1 && rows[0]!.dir ? texts.downloadZip : texts.download),
  order: 50,
  bar: true,
  mutates: false,
  when: () => true,
  // One item downloads from its own address, a folder as a zip; several go in one zip by a code.
  href: (rows, ctx) => (rows.length === 1 ? downloadUrl(ctx.machine, rows[0]!.path) : undefined),
  run: (rows, ctx) =>
    downloadMany(
      ctx.machine,
      rows.map((r) => r.path),
    ),
})

registerRowAction({
  id: 'set-root',
  label: () => texts.setAsRoot,
  order: 90,
  mutates: false,
  when: (row) => row.dir,
  run: (rows) => setRoot(rows[0]!.path),
})

// Touch has no Ctrl or Shift: selecting starts from a row's menu.
registerRowAction({
  id: 'select',
  label: () => texts.select,
  order: 100,
  mutates: false,
  when: () => touchPrimary(),
  run: (rows, ctx) => startSelectMode(ctx.machine, rows),
})
