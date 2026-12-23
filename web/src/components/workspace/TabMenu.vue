<script setup lang="ts">
// The menu of a tab (PRD-42 decision 14), asked for on any tab bar with a right click or the keyboard
// (`tabMenu`): moves the tab to a new window, and from a detached window to the main one.
import { computed, nextTick, onBeforeUnmount, shallowRef, useTemplateRef, watch } from 'vue'
import { texts } from '../../texts'
import { detached, me } from '../../windows/me'
import { moveToMain, moveToNewWindow } from '../../windows/move'
import { tabMenu } from '../../workspace/tabDrag'
import { tabKey, tabs } from '../../workspace/tabs'
import { useAnchoredPopover } from '../ui/anchoredPopover'

const WIDTH = 200
const ITEM_HEIGHT = 32
const MARGIN = 8

const items = computed(() => [
  { id: 'new-window', label: texts.moveToNewWindow, run: moveToNewWindow },
  ...(detached.value
    ? [{ id: 'main-window', label: texts.moveToMainWindow, run: (key: string) => void moveToMain(key) }]
    : []),
])

/** The button of the tab. */
const anchor = shallowRef<HTMLElement | null>(null)
const panelEl = useTemplateRef<HTMLElement>('panel')
const buttons = () => [...(panelEl.value?.querySelectorAll<HTMLElement>('[role=menuitem]') ?? [])]

function placeFor(): Record<string, string> {
  const { x, y } = tabMenu.value!
  const height = items.value.length * ITEM_HEIGHT + 10
  const within = (at: number, size: number, room: number) =>
    `${Math.max(MARGIN, Math.min(at, room - MARGIN - size))}px`
  return {
    left: within(x, WIDTH, window.innerWidth),
    top: within(y, height, window.innerHeight),
    width: `${WIDTH}px`,
  }
}
const { open, place, show, hide, onEscape, onFocusOut } = useAnchoredPopover(
  anchor,
  panelEl,
  placeFor,
  () => buttons()[0],
)

watch(
  tabMenu,
  async (asked) => {
    hide(false)
    if (asked === null || me.value === null) return
    const all = document.querySelectorAll<HTMLElement>('[data-part-box] [data-key]')
    anchor.value = [...all].find((b) => b.dataset.key === asked.key) ?? null
    await nextTick()
    if (anchor.value && tabMenu.value === asked) await show()
  },
  { flush: 'post' },
)
// Its tab went by itself: the conversation was deleted, say.
watch(tabs, (now) => {
  if (!now.some((t) => tabKey(t) === tabMenu.value?.key)) hide(false)
})

// A press on the tab itself closes it, too: it goes to the tab.
function onPress(e: PointerEvent) {
  if (!panelEl.value?.contains(e.target as Node)) hide(false)
}
document.addEventListener('pointerdown', onPress, true)
onBeforeUnmount(() => document.removeEventListener('pointerdown', onPress, true))

function onKey(e: KeyboardEvent) {
  if (onEscape(e)) return
  if (e.key === 'Tab') {
    hide(false)
    return
  }
  const all = buttons()
  const at = all.indexOf(document.activeElement as HTMLElement)
  const to = {
    ArrowDown: (at + 1) % all.length,
    ArrowUp: (at - 1 + all.length) % all.length,
    Home: 0,
    End: all.length - 1,
  }[e.key]
  if (to === undefined) return
  e.preventDefault()
  all[to]!.focus()
}

function pick(run: (key: string) => void) {
  const { key } = tabMenu.value!
  hide(true)
  // In the click itself, or the browser blocks the window.
  run(key)
}
</script>

<template>
  <!-- The key that asks for the menu may ask for the browser's own as well, here by then. -->
  <div
    ref="panel"
    popover="manual"
    role="menu"
    tabindex="-1"
    :aria-label="texts.moreActions"
    class="fixed inset-auto m-0 hidden flex-col rounded-lg border border-line bg-surface py-1 text-[13px] text-fg shadow-md outline-none open:flex"
    :style="place"
    :data-open="open"
    data-test="tab-menu"
    @keydown="onKey"
    @focusout="onFocusOut"
    @contextmenu.prevent
  >
    <button
      v-for="item in items"
      :key="item.id"
      type="button"
      role="menuitem"
      tabindex="-1"
      class="mx-1 rounded-md px-2 py-1.5 text-left hover:bg-surface-hover focus:bg-surface-hover focus:outline-none"
      :data-action="item.id"
      @click="pick(item.run)"
    >
      {{ item.label }}
    </button>
  </div>
</template>
