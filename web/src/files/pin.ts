import { readonly, ref, type Ref } from 'vue'
import { dropFirstPlace, followCurrent } from './panel'
import { panes } from './panes'

const on = ref(false)
export const pinned: Readonly<Ref<boolean>> = readonly(on)

export function pinMain(): void {
  if (panes.main.location === null) return
  dropFirstPlace()
  on.value = true
}

export function unpinMain(): void {
  if (!on.value) return
  on.value = false
  followCurrent()
}

export function setPinned(to: boolean): void {
  on.value = to
}
