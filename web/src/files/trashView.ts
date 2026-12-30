import { effectScope, reactive, watch, type EffectScope } from 'vue'
import { lockState } from '../lock'
import { session } from '../session'
import { allPanes, type Pane, type PaneId, paneOf } from './panes'

const open = reactive(new Set<PaneId>())

const returnTo = new Map<PaneId, HTMLElement>()
const seen = new Map<PaneId, { moves: number; key: string | null }>()

export function trashOpen(pane: PaneId): boolean {
  return open.has(pane)
}

export function openTrash(pane: PaneId): void {
  const list = paneOf(pane)
  if (!list) return
  seen.set(pane, { moves: list.moves, key: seen.get(pane)?.key ?? null })
  const el = document.activeElement
  if (el instanceof HTMLElement && el !== document.body) returnTo.set(pane, el)
  else returnTo.delete(pane)
  open.add(pane)
}

export function closeTrash(pane: PaneId): void {
  open.delete(pane)
}

export function focusBefore(pane: PaneId): HTMLElement | null {
  const el = returnTo.get(pane)
  returnTo.delete(pane)
  return el?.isConnected ? el : null
}

let scope: EffectScope | null = null

const keyOf = ({ location: loc }: Pane) => {
  return loc && `${loc.machine}\u0000${loc.root}`
}

export function startTrashView(): void {
  scope?.stop()
  open.clear()
  returnTo.clear()
  seen.clear()
  scope = effectScope()
  scope.run(() => {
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
