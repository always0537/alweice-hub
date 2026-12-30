// Without the "window-management" permission a browser puts a window at the edge of this screen. It
// asks the user when the screens are read, in a click.
import { effectScope, type EffectScope, onScopeDispose } from 'vue'
import type { Rect } from '../workspace/parts'
import { me, settled } from './me'
import { groupRecords } from './records'

let permission: PermissionStatus | null = null

function isOnThisScreen(x: number, y: number): boolean {
  const { availLeft: left = 0, availTop: top = 0, width, height } = window.screen
  return x >= left && x < left + width && y >= top && y < top + height
}

export const canOpenAt = (x: number, y: number): boolean =>
  permission?.state === 'granted' || isOnThisScreen(x, y)

const areaOf = (s: Screen): Rect => ({
  x: s.availLeft ?? 0,
  y: s.availTop ?? 0,
  width: s.availWidth,
  height: s.availHeight,
})

export async function screensNow(): Promise<Rect[]> {
  if (permission?.state === 'granted') {
    try {
      const details = await window.getScreenDetails?.()
      if (details) return details.screens.map(areaOf)
    } catch {
    }
  }
  return [areaOf(window.screen)]
}

const isSpread = (): boolean =>
  [...groupRecords()].some(([id, { bounds, left, waiting }]) => {
    if (id === me.value?.id || bounds === null || left !== undefined || waiting) return false
    return !isOnThisScreen(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2)
  })

let scope: EffectScope | null = null

export async function startScreens(): Promise<void> {
  await settled
  if (me.value === null || scope) return
  scope = effectScope(true)
  scope.run(() => {
    let asked = false
    const onClick = () => {
      if (asked || !me.value?.main || permission?.state !== 'prompt') return
      if (!window.screen.isExtended || !isSpread()) return
      asked = true
      window.getScreenDetails?.().catch(() => {})
    }
    window.addEventListener('click', onClick, true)
    onScopeDispose(() => window.removeEventListener('click', onClick, true))
  })
  try {
    permission = await navigator.permissions.query({ name: 'window-management' as PermissionName })
  } catch {
    // A browser that does not know this permission throws.
  }
}

export function stopScreens(): void {
  scope?.stop()
  scope = null
  permission = null
}
