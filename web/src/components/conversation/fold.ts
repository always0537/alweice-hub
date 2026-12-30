import type { InjectionKey } from 'vue'

export interface FoldControl {
  reveal(index: number): Promise<void>
  elementOf(index: number): HTMLElement | null
}

export const foldControlKey: InjectionKey<FoldControl> = Symbol('foldControl')
