// Whether the files panel shows the transfers between machines (PRD-39 C6) in place of its tree.
// As with Recently deleted the tree stays mounted, only hidden, so going back finds it scrolled
// and opened as it was. Unlike Recently deleted the list is about every machine: the panel moving
// on its own (another conversation's tab) leaves it open; the user moving it (Places, the bar)
// closes it from there, and signing out or locking closes it here.
import { effectScope, reactive, watch, type EffectScope } from 'vue'
import { lockState } from '../lock'
import { session } from '../session'
import { closeTrash } from './trashView'

export const transfersView = reactive({ open: false })

/** What had the focus when the list opened, to give it back on the way out. */
let returnTo: HTMLElement | null = null

/** Shows the list in place of the tree (and of Recently deleted); already shown, nothing moves. */
export function openTransfers(): void {
  if (transfersView.open) return
  const el = document.activeElement
  returnTo = el instanceof HTMLElement && el !== document.body ? el : null
  closeTrash()
  transfersView.open = true
}

export function closeTransfers(): void {
  transfersView.open = false
}

/** The element to give the focus back to once the list closed; `null` when it is gone. */
export function focusBeforeTransfers(): HTMLElement | null {
  const el = returnTo
  returnTo = null
  return el?.isConnected ? el : null
}

let scope: EffectScope | null = null

/** App calls it in its setup, with `startTrashView`: every mounted App starts on the tree. */
export function startTransfersView(): void {
  scope?.stop()
  transfersView.open = false
  returnTo = null
  scope = effectScope()
  scope.run(() => {
    watch(
      () => !session.signedIn || lockState.locked,
      (away) => {
        if (away) closeTransfers()
      },
    )
  })
}
