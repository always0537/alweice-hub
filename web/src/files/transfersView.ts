// Whether the files panel shows the transfers between machines (PRD-39 C6): in place of the main
// list's tree while that list is alone, over all the lists when there are more (PRD-43). As with
// Recently deleted the trees stay mounted, only hidden, so going back finds them scrolled and
// opened as they were. Unlike Recently deleted the list is about every machine: the panel moving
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
import { MAIN, panes } from './panes'
import { closeTrash } from './trashView'

export const transfersView = reactive({ open: false })

/** What had the focus when the list opened, to give it back on the way out. */
let returnTo: HTMLElement | null = null

/** The list is drawn anew where it was open, which is not the user opening it. */
let drawnAnew = false

/** Shows the list; the main file list alone, its Recently deleted closes. Shown, nothing moves. */
export function openTransfers(): void {
  if (transfersView.open) return
  const el = document.activeElement
  returnTo = el instanceof HTMLElement && el !== document.body ? el : null
  if (panes.extra.length === 0) closeTrash(MAIN)
  transfersView.open = true
}

export function closeTransfers(): void {
  transfersView.open = false
}

/** Whether the list just drawn is to take the focus. */
export function takesFocus(): boolean {
  const takes = !drawnAnew
  drawnAnew = false
  return takes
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
  drawnAnew = false
  scope = effectScope()
  scope.run(() => {
    // The last list beside the main one gone (its machine removed) while the transfers are open:
    // they go in the main one's tree's place, as if opened there. The focus stays with whoever
    // has it, unless that is the transfers list itself.
    watch(
      () => panes.extra.length > 0,
      (several) => {
        if (several || !transfersView.open) return
        closeTrash(MAIN)
        const drawn = document.querySelector('[data-test=transfers]')
        drawnAnew = drawn !== null && !drawn.contains(document.activeElement)
      },
    )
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
