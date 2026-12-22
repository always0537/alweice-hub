// Registers uploading (PRD-38 C7) on the tree's extension points: the top Upload button, the
// folder menu's items, and files dropped from the desktop. App imports it once.
import UploadProgress from '../components/files/UploadProgress.vue'
import { texts } from '../texts'
import { touchPrimary } from '../touch'
import { droppedOf, entriesOf } from './dropEntries'
import { addPanelFooter } from './footer'
import { filesManage } from './manage'
import {
  onDropOnFolder,
  registerRowAction,
  registerTopAction,
  type EntryRow,
  type RowContext,
} from './treeActions'
import { pickFiles, pickFolder } from './uploadPick'
import { startUpload } from './uploads'

addPanelFooter('upload', 30, UploadProgress, 'area')

registerTopAction({
  id: 'upload',
  label: () => texts.upload,
  icon: 'arrowUp',
  order: 10,
  mutates: true,
  run: ({ machine, root }) => pickFiles(machine, root),
  // A phone's browser cannot choose a folder (decision 28): no arrow there.
  more: () =>
    touchPrimary()
      ? []
      : [
          {
            id: 'upload-files',
            label: () => texts.uploadFiles,
            run: ({ machine, root }) => pickFiles(machine, root),
          },
          {
            id: 'upload-folder',
            label: () => texts.uploadFolder,
            run: ({ machine, root }) => pickFolder(machine, root),
          },
        ],
})

// Not `mutates`: that hides them on a protected folder, and the folders above Hub's own folder
// are protected yet take new items. Whether this one does is its `inside`; whether the machine
// can change files is asked here instead.
const takesUploads = (row: EntryRow, ctx: RowContext) =>
  row.dir && filesManage(ctx.machine) === 'ok' && ctx.canPutInto(row)

registerRowAction({
  id: 'upload-here',
  label: () => texts.uploadHere,
  order: 70,
  mutates: false,
  when: takesUploads,
  run: (rows, ctx) => pickFiles(ctx.machine, rows[0]!.path),
})

registerRowAction({
  id: 'upload-folder-here',
  label: () => texts.uploadFolder,
  order: 71,
  mutates: false,
  when: (row, ctx) => !touchPrimary() && takesUploads(row, ctx),
  run: (rows, ctx) => pickFolder(ctx.machine, rows[0]!.path),
})

// Files from the desktop only: rows dragged within the tree carry no files.
onDropOnFolder({
  accepts: (e) => e.dataTransfer?.types.includes('Files') ?? false,
  drop: ({ machine, folder }, e) => {
    if (!e.dataTransfer) return
    entriesOf(droppedOf(e.dataTransfer))
      .then((entries) => {
        if (entries.length > 0) startUpload(machine, folder, entries)
      })
      .catch((err) => console.error(err))
  },
})
