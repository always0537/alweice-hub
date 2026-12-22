// Whether the files panel shows Recently deleted (PRD-38 C8) in place of its tree. The tree stays
// mounted meanwhile, only hidden, so going back finds it scrolled and opened as it was. The view
// is about one machine and one place: moving the panel elsewhere, signing out or locking goes
// back to the tree.
import { effectScope, reactive, watch, type EffectScope } from 'vue'
import { lockState } from '../lock'
import { session } from '../session'
import { panes } from './panes'

export const trashView = reactive({ open: false })

/** What had the focus when the view opened, to give it back on the way out. */
let returnTo: HTMLElement | null = null
/** The list's `moves` when the view opened. */
let openedAt = 0

export function openTrash(): void {
  openedAt = panes.main.moves
  const el = document.activeElement
  returnTo = el instanceof HTMLElement && el !== document.body ? el : null
  trashView.open = true
}

export function closeTrash(): void {
  trashView.open = false
}

/** The element to give the focus back to once the view closed; `null` when it is gone. */
export function focusBefore(): HTMLElement | null {
  const el = returnTo
  returnTo = null
  return el?.isConnected ? el : null
}

let scope: EffectScope | null = null

const keyOf = () => {
  const loc = panes.main.location
  return loc && `${loc.machine}\u0000${loc.root}`
}

/** App calls it in its setup, with `startFilePanel`: every mounted App starts on the tree. */
export function startTrashView(): void {
  scope?.stop()
  trashView.open = false
  returnTo = null
  scope = effectScope()
  scope.run(() => {
    // A move (`moves`) to another machine or root leaves. The tree closing a folder found gone
    // is a move that keeps the root, and the root read as the machine spells it, or renamed in
    // the Hub, is no move: the view stays for both. Places picking the root shown leaves too, but
    // from Places itself.
    let shown = keyOf()
    watch(
      () => [panes.main.location, keyOf()] as const,
      ([, key]) => {
        const moved = panes.main.moves !== openedAt
        openedAt = panes.main.moves
        if (moved && key !== shown) closeTrash()
        shown = key
      },
    )
    watch(
      () => !session.signedIn || lockState.locked,
      (away) => {
        if (away) closeTrash()
      },
    )
  })
}
