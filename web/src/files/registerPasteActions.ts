// Cut, copy and paste in the files panel's tree (PRD-38 C6b), registered on the tree's extension
// point; App imports it once.
import { texts } from '../texts'
import { setClipboard } from './clipboard'
import { filesManage } from './manage'
import { clearSelection, registerRowAction, type EntryRow, type RowContext } from './treeActions'

function keep(op: 'copy' | 'move', rows: EntryRow[], ctx: RowContext) {
  setClipboard({ machine: ctx.machine, op, paths: rows.map((r) => r.path) })
  clearSelection()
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
