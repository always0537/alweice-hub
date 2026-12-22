// Whether the files panel shows the transfers between machines (PRD-39 C6) in place of its tree.
// As with Recently deleted the tree stays mounted, only hidden, so going back finds it scrolled
// and opened as it was. Unlike Recently deleted the list is about every machine: the panel moving
// on its own (another conversation's tab) leaves it open; the user moving it (Places, the bar)
// closes it from there, and signing out or locking closes it here.
//
// An address with `?transfers` (the service worker opens one for a clicked transfer notice, I15)
// opens the panel on the list; the query then goes.
import { effectScope, reactive, watch, type EffectScope } from 'vue'
import type { Router } from 'vue-router'
import { lockState } from '../lock'
import { session } from '../session'
import { openRightPanel } from '../workspace/layout'
import { MAIN } from './panes'
import { closeTrash } from './trashView'

export const transfersView = reactive({ open: false })

/** What had the focus when the list opened, to give it back on the way out. */
let returnTo: HTMLElement | null = null

/**
 * Shows the list in place of the main list's tree (and of its Recently deleted); already shown,
 * nothing moves.
 */
export function openTransfers(): void {
  if (transfersView.open) return
  const el = document.activeElement
  returnTo = el instanceof HTMLElement && el !== document.body ? el : null
  closeTrash(MAIN)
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
export function startTransfersView(router: Router): void {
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
    // `?transfers` has no value: vue-router reads it as `null`.
    watch(
      () => 'transfers' in router.currentRoute.value.query,
      async (asked) => {
        if (!asked) return
        const route = router.currentRoute.value
        const query = { ...route.query }
        delete query.transfers
        // The address first: App closes the drawer on a narrow screen whenever the address
        // changes, so opening it before would be undone at once.
        await router.replace({ path: route.path, query, hash: route.hash })
        openRightPanel()
        openTransfers()
      },
      { immediate: true },
    )
  })
}
