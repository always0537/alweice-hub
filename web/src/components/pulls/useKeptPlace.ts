import { onBeforeUpdate, onUpdated, type Ref } from 'vue'

interface Place {
  row: HTMLElement
  top: number
}

const isFocusLost = () =>
  document.activeElement === null || document.activeElement === document.body

export function useKeptPlace(list: Readonly<Ref<HTMLElement | null>>): void {
  let seen: Place[] = []
  let focused: HTMLElement | null = null

  const topIn = (box: HTMLElement, row: HTMLElement) =>
    row.getBoundingClientRect().top - box.getBoundingClientRect().top

  onBeforeUpdate(() => {
    const box = list.value
    if (box === null) return
    const { top } = box.getBoundingClientRect()
    seen = [...box.querySelectorAll<HTMLElement>('[data-pull]')]
      .filter((row) => row.getBoundingClientRect().bottom > top)
      .map((row) => ({ row, top: topIn(box, row) }))
    const active = document.activeElement
    focused = active instanceof HTMLElement && box.contains(active) ? active : null
  })

  onUpdated(() => {
    const box = list.value
    if (box === null) return
    const first = seen.find(({ row }) => row.isConnected)
    if (first) box.scrollTop += topIn(box, first.row) - first.top
    if (focused !== null && isFocusLost()) focused.focus({ preventScroll: true })
  })
}
