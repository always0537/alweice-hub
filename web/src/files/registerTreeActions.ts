// Registers the tree's own actions (PRD-38 C6a) on its extension point; App imports it once.
// Later parts register theirs the same way, from modules of their own.
import { downloadUrl } from './api'
import { downloadMany } from './manage'
import { setRoot } from './panel'
import { registerRowAction } from './treeActions'
import { texts } from '../texts'

registerRowAction({
  id: 'download',
  label: (rows) => (rows?.length === 1 && rows[0]!.dir ? texts.downloadZip : texts.download),
  order: 50,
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
