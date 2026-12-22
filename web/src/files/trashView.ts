// Which file lists show Recently deleted (PRD-38 C8) in place of their tree. The tree stays mounted
// meanwhile, only hidden, so going back finds it scrolled and opened as it was. The view is about
// one machine and one place: moving its list elsewhere, signing out or locking goes back to the
// tree.
import { effectScope, reactive, watch, type EffectScope } from 'vue'
import { lockState } from '../lock'
import { session } from '../session'
import { allPanes, type Pane, type PaneId, paneOf } from './panes'

const open = reactive(new Set<PaneId>())

/** What had the focus when each list's view opened, to give it back on the way out. */
const returnTo = new Map<PaneId, HTMLElement>()
/** Where each list was last seen: its `moves`, and its machine and root. */
const seen = new Map<PaneId, { moves: number; key: string | null }>()

export function trashOpen(pane: PaneId): boolean {
  return open.has(pane)
}

export function openTrash(pane: PaneId): void {
  const list = paneOf(pane)
  if (!list) return
  // Moves up to now do not close it, only those from here on.
  seen.set(pane, { moves: list.moves, key: seen.get(pane)?.key ?? null })
  const el = document.activeElement
  if (el instanceof HTMLElement && el !== document.body) returnTo.set(pane, el)
  else returnTo.delete(pane)
  open.add(pane)
}

export function closeTrash(pane: PaneId): void {
  open.delete(pane)
}

/** The element to give the focus back to once the view closed; `null` when it is gone. */
export function focusBefore(pane: PaneId): HTMLElement | null {
  const el = returnTo.get(pane)
  returnTo.delete(pane)
  return el?.isConnected ? el : null
}

let scope: EffectScope | null = null

const keyOf = ({ location: loc }: Pane) => {
  return loc && `${loc.machine}\u0000${loc.root}`
}

/** App calls it in its setup, with `startFilePanel`: every mounted App starts on the tree. */
export function startTrashView(): void {
  scope?.stop()
  open.clear()
  returnTo.clear()
  seen.clear()
  scope = effectScope()
  scope.run(() => {
    // A move (`moves`) to another machine or root leaves. The tree closing a folder found gone
    // is a move that keeps the root, and the root read as the machine spells it, or renamed in
    // the Hub, is no move: the view stays for both. Places picking the root shown leaves too, but
    // from Places itself.
    watch(
      () => allPanes().map((pane) => ({ pane, at: pane.location, key: keyOf(pane) })),
      (now) => {
        const ids = new Set(now.map(({ pane }) => pane.id))
        for (const id of [...seen.keys()].filter((id) => !ids.has(id))) {
          closeTrash(id)
          returnTo.delete(id)
          seen.delete(id)
        }
        for (const { pane, key } of now) {
          const before = seen.get(pane.id)
          if (before && before.moves !== pane.moves && before.key !== key) closeTrash(pane.id)
          seen.set(pane.id, { moves: pane.moves, key })
        }
      },
      { immediate: true },
    )
    watch(
      () => !session.signedIn || lockState.locked,
      (away) => {
        if (away) open.clear()
      },
    )
  })
}
