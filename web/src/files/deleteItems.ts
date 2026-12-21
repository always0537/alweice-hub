// Deleting items of the tree (PRD-38 C6a, decisions 11 and 18): nothing is asked first, they go to
// the machine's trash, and the notice offers Undo for 10 seconds. Items whose disk has no trash
// are asked about once, all together, and deleted forever only if the user says so; both rounds
// are told in one notice, whose Undo puts back what went to the trash.
import { reactive } from 'vue'
import type { MachineId } from '../api'
import { deletePaths, restoreAsking, type ItemResult } from './manage'
import { notify } from './notice'
import { isUnder } from './panel'
import { baseName, parentOf, pathKey } from './path'
import { refreshFolder } from './tree'
import { clearSelection, confirmWorkFolders } from './treeActions'

/** The question about deleting forever, while it is asked; `ForeverConfirm` shows it. */
export const foreverAsk = reactive({
  names: null as string[] | null,
})
let answerForever: ((yes: boolean) => void) | null = null

/** Answers the question asked (`ForeverConfirm`'s buttons, or it going away). */
export function answerForeverAsk(yes: boolean): void {
  const answer = answerForever
  answerForever = null
  foreverAsk.names = null
  answer?.(yes)
}

function askForever(names: string[]): Promise<boolean> {
  answerForeverAsk(false)
  foreverAsk.names = names
  return new Promise((resolve) => (answerForever = resolve))
}

/** Reads again the folders `paths` were in, each once: they show without them now. */
function refreshParents(m: MachineId, paths: string[]): void {
  const parents = new Map<string, string>()
  for (const path of paths) {
    const parent = parentOf(m, path)
    if (parent !== null) parents.set(pathKey(m, parent), parent)
  }
  for (const parent of parents.values()) void refreshFolder(m, parent)
}

export async function deleteItems(m: MachineId, chosen: string[]): Promise<void> {
  // An item inside a folder also chosen goes with that folder: sent on its own, the core would
  // find it gone and count it as failed.
  const paths = chosen.filter((p) => !chosen.some((q) => isUnder(m, p, q)))
  if (paths.length === 0 || !(await confirmWorkFolders(m, paths))) return
  const first = await deletePaths(m, paths)
  let results: ItemResult[] = first
  const noTrash = first.filter((r) => r.error?.code === 'NO_TRASH')
  if (noTrash.length > 0 && (await askForever(noTrash.map((r) => baseName(m, r.path))))) {
    const second = await deletePaths(
      m,
      noTrash.map((r) => r.path),
      true,
    )
    const forever = new Map(second.map((r) => [pathKey(m, r.path), r]))
    results = first.map((r) =>
      r.error?.code === 'NO_TRASH' ? (forever.get(pathKey(m, r.path)) ?? r) : r,
    )
  }
  // Undo is for what went to the trash; what was deleted forever is not in it.
  const trashed = new Map<string, string>()
  for (const r of first) {
    if (r.trashId !== undefined && r.error === undefined) trashed.set(r.trashId, baseName(m, r.path))
  }
  const ids = [...trashed.keys()]
  notify({
    action: 'Deleted',
    items: results.map((r) =>
      r.error ? { name: baseName(m, r.path), error: r.error } : { name: baseName(m, r.path) },
    ),
    undo:
      ids.length === 0
        ? undefined
        : () =>
            void restoreAsking(m, ids, (id) => trashed.get(id) ?? id)
              .then(() => refreshParents(m, paths))
              .catch((e: unknown) => console.error(e)),
  })
  clearSelection()
  refreshParents(
    m,
    results.filter((r) => r.error === undefined).map((r) => r.path),
  )
}
