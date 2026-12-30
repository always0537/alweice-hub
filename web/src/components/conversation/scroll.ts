import type { InjectionKey, Ref } from 'vue'

export const SCROLLED_UP_PX = 120

export function isScrolledUp(el: {
  scrollHeight: number
  scrollTop: number
  clientHeight: number
}): boolean {
  return el.scrollHeight - el.scrollTop - el.clientHeight > SCROLLED_UP_PX
}

export const pictureScrollKey: InjectionKey<{
  scroller: Readonly<Ref<HTMLElement | null>>
  scrolledUp: Readonly<Ref<boolean>>
  toBottom: () => void
}> = Symbol('pictureScroll')
