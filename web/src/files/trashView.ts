// Whether the files panel shows Recently deleted (PRD-38 C8) in place of its tree. The tree stays
// mounted meanwhile, only hidden, so going back finds it scrolled and opened as it was. The view
// is about one machine and one place: moving the panel elsewhere, signing out or locking goes
// back to the tree.
import { effectScope, reactive, watch, type EffectScope } from 'vue'
import { lockState } from '../lock'
import { session } from '../session'
import { moveCount, panelState } from './panel'

export const trashView = reactive({ open: false })

/** What had the focus when the view opened, to give it back on the way out. */
let returnTo: HTMLElement | null = null
/** `moveCount` when the view opened. */
let openedAt = 0

export function openTrash(): void {
  openedAt = moveCount()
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

/** App calls it in its setup, with `startFilePanel`: every mounted App starts on the tree. */
export function startTrashView(): void {
  scope?.stop()
  trashView.open = false
  returnTo = null
  scope = effectScope()
  scope.run(() => {
    // Every move puts a new place, even one to the root shown (Places picked again, which closes
    // its folders). The root read as the machine spells it, or renamed in the Hub, is the same
    // place: not a move (`moveCount`), so the view stays.
    watch(
      () => panelState.location,
      () => {
        if (moveCount() !== openedAt) closeTrash()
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
