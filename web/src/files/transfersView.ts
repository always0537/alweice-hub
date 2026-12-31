import { effectScope, reactive, watch, type EffectScope } from 'vue'
import type { Router } from 'vue-router'
import { lockState } from '../lock'
import { session } from '../session'
import { showRight } from '../workspace/rightView'
import { MAIN, panes } from './panes'
import { closeTrash } from './trashView'

export const transfersView = reactive({ open: false })

let returnTo: HTMLElement | null = null

let drawnAnew = false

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

export function takesFocus(): boolean {
  const takes = !drawnAnew
  drawnAnew = false
  return takes
}

export function focusBeforeTransfers(): HTMLElement | null {
  const el = returnTo
  returnTo = null
  return el?.isConnected ? el : null
}

let scope: EffectScope | null = null

export function startTransfersView(router: Router): void {
  scope?.stop()
  transfersView.open = false
  returnTo = null
  drawnAnew = false
  scope = effectScope()
  scope.run(() => {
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
        await router.replace({ path: route.path, query, hash: route.hash })
        showRight('files')
        openTransfers()
      },
      { immediate: true },
    )
  })
}
