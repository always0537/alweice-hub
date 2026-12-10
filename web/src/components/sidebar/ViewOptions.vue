<script setup lang="ts">
// The sidebar's "View options" button, right of the search box, and the small menu it opens:
// Group by (Project, Status) on top, Sort by (Added, Last sent) below, the current choice of each
// checked. Picking one tells the sidebar and closes the menu. The menu is a popover placed under
// the button (above it when there is more room there); whether it is open is kept here. Escape
// and a click elsewhere close it; Escape gives the focus back to the button. The arrow keys, Home
// and End move between the choices.
import { computed, nextTick, onBeforeUnmount, ref, useId, useTemplateRef } from 'vue'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import type { GroupBy, Prefs, SortBy } from './model'

const { prefs } = defineProps<{ prefs: Prefs }>()
const emit = defineEmits<{ groupBy: [GroupBy]; sortBy: [SortBy] }>()

const GROUP_BYS: readonly GroupBy[] = ['project', 'status']
const SORT_BYS: readonly SortBy[] = ['added', 'lastSent']

const sections = computed(() => [
  {
    key: 'group',
    title: texts.groupBy,
    items: GROUP_BYS.map((g) => ({
      test: `group-by-${g}`,
      label: texts.groupByName[g],
      checked: prefs.groupBy === g,
      pick: () => emit('groupBy', g),
    })),
  },
  {
    key: 'sort',
    title: texts.sortBy,
    items: SORT_BYS.map((s) => ({
      test: `sort-by-${s}`,
      label: texts.sortByName[s],
      checked: prefs.sortBy === s,
      pick: () => emit('sortBy', s),
    })),
  },
])

const menuId = `view-${useId()}`
const buttonEl = useTemplateRef<HTMLButtonElement>('button')
const menuEl = useTemplateRef<HTMLDivElement>('menu')
const open = ref(false)
const place = ref<Record<string, string>>({})

const WIDTH = 200

function position() {
  const r = buttonEl.value!.getBoundingClientRect()
  const width = Math.min(WIDTH, window.innerWidth - 16)
  const left = Math.max(8, Math.min(r.right - width, window.innerWidth - 8 - width))
  const above = r.top - 8
  const below = window.innerHeight - r.bottom - 8
  place.value = {
    left: `${left}px`,
    width: `${width}px`,
    ...(below >= above
      ? { top: `${r.bottom + 4}px`, maxHeight: `${below}px` }
      : { bottom: `${window.innerHeight - r.top + 4}px`, maxHeight: `${above}px` }),
  }
}

/** The menu's choices, top to bottom. */
const items = () => [...(menuEl.value?.querySelectorAll<HTMLElement>('[role=menuitemradio]') ?? [])]

async function show() {
  if (open.value) return
  position()
  open.value = true
  menuEl.value?.showPopover()
  await nextTick()
  const all = items()
  ;(all.find((el) => el.getAttribute('aria-checked') === 'true') ?? all[0] ?? menuEl.value)?.focus()
}

function hide(refocus: boolean) {
  if (!open.value) return
  open.value = false
  menuEl.value?.hidePopover()
  if (refocus) buttonEl.value?.focus()
}

function pick(choose: () => void) {
  choose()
  hide(true)
}

function onKey(e: KeyboardEvent) {
  if (!open.value) return
  if (e.key === 'Escape') {
    e.preventDefault()
    e.stopPropagation()
    hide(true)
    return
  }
  const all = items()
  const at = all.indexOf(document.activeElement as HTMLElement)
  const to = {
    ArrowDown: at < 0 ? 0 : (at + 1) % all.length,
    ArrowUp: at < 0 ? all.length - 1 : (at - 1 + all.length) % all.length,
    Home: 0,
    End: all.length - 1,
  }[e.key]
  if (to === undefined || all.length === 0) return
  e.preventDefault()
  all[to]!.focus()
}

/** A click or a focus outside the button and the menu closes it. */
function inside(target: EventTarget | null) {
  return (
    target instanceof Node &&
    (buttonEl.value?.contains(target) === true || menuEl.value?.contains(target) === true)
  )
}
function onPointerDown(e: PointerEvent) {
  if (open.value && !inside(e.target)) hide(false)
}
function onFocusOut(e: FocusEvent) {
  if (open.value && e.relatedTarget !== null && !inside(e.relatedTarget)) hide(false)
}
// Placed where the button was: once the page, or a box the button is in, scrolls or resizes it
// would float away. A resize's target is the window, not a node.
function onScroll(e: Event) {
  if (!open.value) return
  if (e.target instanceof Node && buttonEl.value && !e.target.contains(buttonEl.value)) return
  hide(false)
}
document.addEventListener('pointerdown', onPointerDown, true)
window.addEventListener('scroll', onScroll, true)
window.addEventListener('resize', onScroll)
onBeforeUnmount(() => {
  document.removeEventListener('pointerdown', onPointerDown, true)
  window.removeEventListener('scroll', onScroll, true)
  window.removeEventListener('resize', onScroll)
})
</script>

<template>
  <button
    ref="button"
    type="button"
    class="grid size-8 shrink-0 place-items-center rounded-lg text-rail-muted hover:bg-rail-raise hover:text-rail-fg"
    :class="open ? 'bg-rail-raise text-rail-fg' : ''"
    :aria-label="texts.viewOptions"
    :data-tip="texts.viewOptions"
    aria-haspopup="menu"
    :aria-expanded="open"
    :aria-controls="menuId"
    data-test="view-options"
    @click="open ? hide(true) : show()"
    @keydown="onKey"
  >
    <Icon name="list" />
  </button>
  <div
    :id="menuId"
    ref="menu"
    popover="manual"
    role="menu"
    tabindex="-1"
    :aria-label="texts.viewOptions"
    class="scroll-thin fixed inset-auto m-0 hidden flex-col open:flex overflow-y-auto rounded-lg border border-line bg-surface p-1 text-[13px] text-fg shadow-md outline-none"
    :style="place"
    data-test="view-menu"
    @keydown="onKey"
    @focusout="onFocusOut"
  >
    <div
      v-for="(section, i) in sections"
      :key="section.key"
      role="group"
      :aria-labelledby="`${menuId}-${section.key}`"
      :class="i > 0 ? 'mt-1 border-t border-line pt-1' : ''"
    >
      <p
        :id="`${menuId}-${section.key}`"
        class="px-2 pt-1 pb-0.5 text-[11.5px] text-muted"
        data-test="view-menu-title"
      >
        {{ section.title }}
      </p>
      <button
        v-for="item in section.items"
        :key="item.test"
        type="button"
        role="menuitemradio"
        tabindex="-1"
        :aria-checked="item.checked"
        class="flex h-8 w-full items-center gap-2 rounded-md px-2 text-left hover:bg-surface-hover focus-visible:bg-surface-hover"
        :data-test="item.test"
        @click="pick(item.pick)"
      >
        <Icon v-if="item.checked" name="check" :size="14" class="text-accent" data-test="checked" />
        <span v-else class="w-3.5 shrink-0" />
        <span>{{ item.label }}</span>
      </button>
    </div>
  </div>
</template>
