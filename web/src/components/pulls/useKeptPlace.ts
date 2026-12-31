import { onBeforeUpdate, onUpdated, type Ref } from 'vue'

interface Place {
  row: HTMLElement
  top: number
}

const isFocusLost = () =>
  document.activeElement === null || document.activeElement === document.body

const titleOf = (row: HTMLElement) => row.querySelector<HTMLElement>('[data-test=pull-title]')
const actionOf = (row: HTMLElement) => row.querySelector<HTMLElement>('[data-test=pull-action]')

export function useKeptPlace(list: Readonly<Ref<HTMLElement | null>>): void {
  let rows: HTMLElement[] = []
  let seen: Place[] = []
  let focused: HTMLElement | null = null
  let focusedRow = -1

  const topIn = (box: HTMLElement, row: HTMLElement) =>
    row.getBoundingClientRect().top - box.getBoundingClientRect().top

  function landing(): HTMLElement | null {
    const row = rows[focusedRow]
    if (!row) return null
    if (row.isConnected) return actionOf(row) ?? titleOf(row)
    const after = rows.slice(focusedRow + 1)
    const before = rows.slice(0, focusedRow).reverse()
    const next = [...after, ...before].find(({ isConnected }) => isConnected)
    return next ? titleOf(next) : null
  }

  function keepFocus(box: HTMLElement): void {
    if (focused === null || !isFocusLost()) return
    focused.focus({ preventScroll: true })
    if (isFocusLost()) (landing() ?? box).focus()
  }

  onBeforeUpdate(() => {
    const box = list.value
    if (box === null) return
    const { top } = box.getBoundingClientRect()
    rows = [...box.querySelectorAll<HTMLElement>('[data-pull]')]
    seen = rows
      .filter((row) => row.getBoundingClientRect().bottom > top)
      .map((row) => ({ row, top: topIn(box, row) }))
    const active = document.activeElement
    focused = active instanceof HTMLElement && box.contains(active) ? active : null
    focusedRow = rows.findIndex((row) => row.contains(focused))
  })

  onUpdated(() => {
    const box = list.value
    if (box === null) return
    const first = seen.find(({ row }) => row.isConnected)
    if (first) box.scrollTop += topIn(box, first.row) - first.top
    keepFocus(box)
  })
}
