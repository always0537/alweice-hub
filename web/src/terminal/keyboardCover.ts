import { onBeforeUnmount, onMounted, ref, type Ref } from 'vue'
import { keyboardHeight } from '../files/edit/editor'

export function useKeyboardCover(box: Readonly<Ref<HTMLElement | null>>): Readonly<Ref<number>> {
  const covered = ref(0)
  const viewport = window.visualViewport

  function follow(): void {
    const isZoomed = (viewport?.scale ?? 1) > 1
    if (!viewport || !box.value || isZoomed) return
    covered.value = keyboardHeight(box.value.getBoundingClientRect().bottom, viewport)
  }

  onMounted(follow)
  viewport?.addEventListener('resize', follow)
  viewport?.addEventListener('scroll', follow)
  onBeforeUnmount(() => {
    viewport?.removeEventListener('resize', follow)
    viewport?.removeEventListener('scroll', follow)
  })
  return covered
}
