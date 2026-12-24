// Deleting items of the tree (PRD-38 C6a, decisions 11 and 18): nothing is asked first, they go to
// the machine's trash, and the notice offers Undo for 10 seconds. Items whose disk has no trash
// are asked about once, all together, and deleted forever only if the user says so; both rounds
// are told in one notice, whose Undo puts back what went to the trash.
//
// Delete permanently asks first, then takes the same way: into the trash and out of it by id. The
// core deletes what leaves the trash in the background, but `forever: true` within the request,
// which a big folder would keep open for long; only items without a trash go that way.
import { reactive } from 'vue'
import type { MachineId } from '../api'
import { texts } from '../texts'
import { deletePaths, deleteTrashed, restoreAsking, type ItemResult } from './manage'
import { notify } from './notice'
import { isUnder } from './panel'
import { baseName, parentOf, pathKey } from './path'
import { refreshFolder } from './tree'
import { clearSelection, confirmWorkFolders } from './treeActions'

/** The question about deleting forever, while it is asked; `ForeverConfirm` shows it. */
export const foreverAsk = reactive({
  title: null as string | null,
  /** The items listed below the title. */
  names: [] as string[],
})
let answerForever: ((yes: boolean) => void) | null = null

/** Answers the question asked (`ForeverConfirm`'s buttons, or it going away). */
export function answerForeverAsk(yes: boolean): void {
  const answer = answerForever
  answerForever = null
  foreverAsk.title = null
  foreverAsk.names = []
  answer?.(yes)
}

function askForever(title: string, names: string[]): Promise<boolean> {
  answerForeverAsk(false)
  foreverAsk.title = title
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

/** Asks before deleting the items `names` permanently: one is in the title, several are listed. */
function askPermanently(names: string[]): Promise<boolean> {
  return names.length === 1
    ? askForever(texts.deleteForeverAsk(names[0]!), [])
    : askForever(texts.deleteManyForeverAsk(names.length), names)
}

/** Deletes `chosen` on machine `m`: into its trash, or `permanently`, which is asked first. */
export async function deleteItems(
  m: MachineId,
  chosen: string[],
  permanently = false,
): Promise<void> {
  // An item inside a folder also chosen goes with that folder: sent on its own, the core would
  // find it gone and count it as failed.
  const paths = chosen.filter((p) => !chosen.some((q) => isUnder(m, p, q)))
  if (paths.length === 0 || !(await confirmWorkFolders(m, paths))) return
  const namesOf = (results: ItemResult[]) => results.map((r) => baseName(m, r.path))
  if (permanently && !(await askPermanently(paths.map((p) => baseName(m, p))))) return
  const first = await deletePaths(m, paths)
  const trashed = new Map<string, string>()
  for (const r of first) {
    if (r.trashId !== undefined && r.error === undefined) trashed.set(r.trashId, baseName(m, r.path))
  }
  const ids = [...trashed.keys()]
  let results: ItemResult[] = first
  if (permanently && ids.length > 0) {
    const kept = await deleteTrashed(m, ids)
    results = results.map((r) =>
      r.trashId !== undefined && kept.has(r.trashId)
        ? { path: r.path, error: { code: 'STILL_IN_TRASH', message: texts.stillInTrash } }
        : r,
    )
  }
  const noTrash = first.filter((r) => r.error?.code === 'NO_TRASH')
  if (
    noTrash.length > 0 &&
    (permanently || (await askForever(texts.noTrashAsk, namesOf(noTrash))))
  ) {
    const second = await deletePaths(
      m,
      noTrash.map((r) => r.path),
      true,
    )
    const forever = new Map(second.map((r) => [pathKey(m, r.path), r]))
    results = results.map((r) =>
      r.error?.code === 'NO_TRASH' ? (forever.get(pathKey(m, r.path)) ?? r) : r,
    )
  }
  notify({
    action: 'Deleted',
    items: results.map((r) =>
      r.error ? { name: baseName(m, r.path), error: r.error } : { name: baseName(m, r.path) },
    ),
    // Undo is for what went to the trash and stays there.
    undo:
      permanently || ids.length === 0
        ? undefined
        : () =>
            void restoreAsking(m, ids, (id) => trashed.get(id) ?? id)
              .then(() => refreshParents(m, paths))
              .catch((e: unknown) => console.error(e)),
  })
  clearSelection()
  // An item still in the trash has left its folder too.
  refreshParents(
    m,
    results
      .filter((r) => r.error === undefined || r.error.code === 'STILL_IN_TRASH')
      .map((r) => r.path),
  )
}
