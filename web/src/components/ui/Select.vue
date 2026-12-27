<script setup lang="ts">
// A drop-down list in the theme's colors (a native <select> list is drawn by the OS). Keys: Enter,
// Space or the arrows open it; inside, the arrows, Home and End move, Enter or Space picks, Escape
// or Tab closes. A disabled option is shown but skipped by the keys and cannot be picked. The list
// is a popover so dialogs and scroll containers can't clip it; whether it is open is kept here,
// not read from :popover-open.
import { computed, nextTick, onBeforeUnmount, ref, useTemplateRef } from 'vue'
import Icon from './Icon.vue'
import type { IconName } from './icons'

export interface SelectOption {
  id: string
  label: string
  description?: string
  disabled?: boolean
}

const {
  options,
  id,
  labelledby,
  variant = 'field',
  icon,
} = defineProps<{
  options: SelectOption[]
  id: string
  labelledby: string
  /** chip: borderless, sized to its text, for toolbars */
  variant?: 'field' | 'chip'
  icon?: IconName
}>()
const model = defineModel<string>({ required: true })

const buttonEl = useTemplateRef<HTMLButtonElement>('button')
const listEl = useTemplateRef<HTMLUListElement>('list')
const open = ref(false)
const active = ref(0)
const place = ref<Record<string, string>>({})

const current = computed(() => options.find((o) => o.id === model.value))
const optionId = (i: number) => `${id}-option-${i}`

function position() {
  const r = buttonEl.value!.getBoundingClientRect()
  const below = window.innerHeight - r.bottom - 8
  const above = r.top - 8
  const down = below >= 200 || below >= above
  place.value = {
    left: `${Math.max(8, Math.min(r.left, window.innerWidth - 8 - Math.max(r.width, 220)))}px`,
    minWidth: `${variant === 'chip' ? Math.max(r.width, 220) : r.width}px`,
    maxHeight: `${Math.min(320, down ? below : above)}px`,
    ...(down ? { top: `${r.bottom + 4}px` } : { bottom: `${window.innerHeight - r.top + 4}px` }),
  }
}

async function show() {
  if (open.value || options.length === 0) return
  const selected = options.findIndex((o) => o.id === model.value && !o.disabled)
  active.value = selected >= 0 ? selected : Math.max(0, nextEnabled(-1, 1))
  position()
  open.value = true
  listEl.value?.showPopover()
  await nextTick()
  listEl.value?.focus()
  scrollActive()
}

function hide(refocus = true) {
  if (open.value) {
    open.value = false
    listEl.value?.hidePopover()
  }
  if (refocus) buttonEl.value?.focus()
}

/** The first option from `from` (not included) in direction `step` that can be picked, or -1. */
function nextEnabled(from: number, step: 1 | -1): number {
  for (let i = from + step; i >= 0 && i < options.length; i += step) {
    if (!options[i]!.disabled) return i
  }
  return -1
}

/** Moves to the next option that can be picked, or stays. */
function move(from: number, step: 1 | -1) {
  const i = nextEnabled(from, step)
  if (i >= 0) {
    active.value = i
    scrollActive()
  }
}

function pick(i: number) {
  const option = options[i]
  if (!option || option.disabled) return
  model.value = option.id
  hide()
}

function scrollActive() {
  document.getElementById(optionId(active.value))?.scrollIntoView({ block: 'nearest' })
}

function onButtonKey(e: KeyboardEvent) {
  if (['ArrowDown', 'ArrowUp', 'Enter', ' '].includes(e.key)) {
    e.preventDefault()
    show()
  }
}

function onListKey(e: KeyboardEvent) {
  switch (e.key) {
    case 'ArrowDown':
      move(active.value, 1)
      break
    case 'ArrowUp':
      move(active.value, -1)
      break
    case 'Home':
      move(-1, 1)
      break
    case 'End':
      move(options.length, -1)
      break
    case 'Enter':
    case ' ':
      pick(active.value)
      break
    case 'Escape':
      // Closes only the list, not a dialog it is in.
      e.stopPropagation()
      hide()
      break
    case 'Tab':
      hide(false)
      return
    default:
      return
  }
  e.preventDefault()
}

// The list is placed where the button was; once the page, or a box the button is in, scrolls or
// resizes it would float away. Other scrolling is fine: the list itself, or a text field whose
// long value scrolls back as it loses focus. A resize's target is the window, not a node.
function onScroll(e: Event) {
  if (!open.value) return
  if (e.target instanceof Node && buttonEl.value && !e.target.contains(buttonEl.value)) return
  hide(false)
}
window.addEventListener('scroll', onScroll, true)
window.addEventListener('resize', onScroll)
onBeforeUnmount(() => {
  window.removeEventListener('scroll', onScroll, true)
  window.removeEventListener('resize', onScroll)
})

const btn = computed(() =>
  variant === 'chip'
    ? [
        'inline-flex h-7 max-w-full min-w-0 items-center gap-1.5 rounded-md px-2 text-[13px] text-muted transition-colors duration-100 hover:bg-surface-hover hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent',
        open.value ? 'bg-surface-hover text-fg' : '',
      ]
    : [
        'inline-flex h-8 w-full min-w-0 items-center gap-2 rounded-lg border border-line bg-surface pr-2 pl-2.5 text-left text-[13px] text-fg transition-colors duration-100 hover:border-line-strong focus-visible:border-accent focus-visible:outline-none',
        open.value ? 'border-accent' : '',
      ],
)
</script>

<template>
  <button
    :id="id"
    ref="button"
    type="button"
    :class="btn"
    aria-haspopup="listbox"
    :aria-expanded="open"
    :aria-controls="`${id}-list`"
    :aria-labelledby="`${labelledby} ${id}`"
    @mousedown="open && $event.preventDefault()"
    @click="open ? hide() : show()"
    @keydown="onButtonKey"
  >
    <Icon v-if="icon" :name="icon" :size="14" />
    <span class="min-w-0 truncate" :class="variant === 'chip' ? '' : 'flex-1'">{{
      current?.label ?? ''
    }}</span>
    <Icon
      name="chevron"
      :size="variant === 'chip' ? 12 : 13"
      class="transition-transform duration-150 motion-reduce:transition-none"
      :class="[open ? '-rotate-90' : 'rotate-90', variant === 'chip' ? '' : 'text-muted']"
    />
  </button>
  <ul
    :id="`${id}-list`"
    ref="list"
    popover="manual"
    role="listbox"
    tabindex="-1"
    :aria-labelledby="labelledby"
    :aria-activedescendant="optionId(active)"
    class="scroll-thin fixed inset-auto m-0 max-w-[min(420px,calc(100vw-16px))] overflow-y-auto rounded-lg border border-line bg-surface p-1 text-fg shadow-md outline-none"
    :style="place"
    @keydown="onListKey"
    @blur="hide(false)"
  >
    <li
      v-for="(o, i) in options"
      :id="optionId(i)"
      :key="o.id"
      role="option"
      :aria-selected="o.id === model"
      :aria-disabled="o.disabled ? 'true' : undefined"
      class="flex items-start gap-2 rounded-md px-2.5 py-1.5 text-[13px]"
      :class="[
        o.disabled ? 'cursor-default opacity-45' : 'cursor-pointer',
        i === active ? 'bg-surface-hover' : '',
      ]"
      @mousedown.prevent="pick(i)"
      @mousemove="o.disabled || (active = i)"
    >
      <span class="min-w-0 flex-1">
        <span class="block truncate" :class="o.id === model ? 'font-medium text-accent' : ''">{{
          o.label
        }}</span>
        <span v-if="o.description" class="block text-xs wrap-anywhere text-muted">{{ o.description }}</span>
      </span>
      <Icon v-if="o.id === model" name="check" :size="14" class="mt-0.5 text-accent" />
    </li>
  </ul>
</template>
