<script setup lang="ts">
// A drop-down list: a button that opens a listbox. Keys: Enter, Space or the arrows open it;
// inside, the arrows, Home and End move, Enter or Space picks, Escape or Tab closes. A disabled
// option is shown but skipped by the keys and cannot be picked.
import { computed, nextTick, ref } from 'vue'

export interface Option {
  value: string
  label: string
  disabled?: boolean
}

const props = defineProps<{ id: string; options: Option[]; labelledby: string }>()
const model = defineModel<string>({ required: true })

const open = ref(false)
const active = ref(0)
const list = ref<HTMLElement>()
const button = ref<HTMLButtonElement>()

const selectedLabel = computed(
  () => props.options.find((o) => o.value === model.value)?.label ?? '',
)
const optionId = (i: number) => `${props.id}-option-${i}`

async function show() {
  if (props.options.length === 0) return
  open.value = true
  const selected = props.options.findIndex((o) => o.value === model.value && !o.disabled)
  active.value = selected >= 0 ? selected : Math.max(0, nextEnabled(-1, 1))
  await nextTick()
  list.value?.focus()
}

function hide(refocus = true) {
  open.value = false
  if (refocus) button.value?.focus()
}

/** The first option from `from` (not included) in direction `step` that can be picked, or -1. */
function nextEnabled(from: number, step: 1 | -1): number {
  for (let i = from + step; i >= 0 && i < props.options.length; i += step) {
    if (!props.options[i]!.disabled) return i
  }
  return -1
}

/** Moves to the next option that can be picked, or stays. */
function move(from: number, step: 1 | -1) {
  const i = nextEnabled(from, step)
  if (i >= 0) active.value = i
}

function pick(i: number) {
  const option = props.options[i]
  if (!option || option.disabled) return
  model.value = option.value
  hide()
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
      move(props.options.length, -1)
      break
    case 'Enter':
    case ' ':
      pick(active.value)
      break
    case 'Escape':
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
</script>

<template>
  <div class="relative">
    <button
      :id="id"
      ref="button"
      type="button"
      aria-haspopup="listbox"
      :aria-expanded="open"
      :aria-labelledby="`${labelledby} ${id}`"
      class="flex w-full items-center justify-between rounded border border-slate-300 px-3 py-2 text-left"
      @mousedown="open && $event.preventDefault()"
      @click="open ? hide() : show()"
      @keydown="onButtonKey"
    >
      <span>{{ selectedLabel }}</span>
      <span aria-hidden="true" class="text-slate-500">▾</span>
    </button>
    <ul
      v-if="open"
      ref="list"
      role="listbox"
      tabindex="-1"
      :aria-labelledby="labelledby"
      :aria-activedescendant="optionId(active)"
      class="absolute z-20 mt-1 w-full rounded border border-slate-300 bg-white py-1 shadow-lg focus:outline-none"
      @keydown="onListKey"
      @blur="hide(false)"
    >
      <li
        v-for="(option, i) in options"
        :id="optionId(i)"
        :key="option.value"
        role="option"
        :aria-selected="option.value === model"
        :aria-disabled="option.disabled ? 'true' : undefined"
        :class="[
          'px-3 py-1.5',
          option.disabled ? 'cursor-default text-slate-400' : 'cursor-pointer',
          i === active ? 'bg-slate-100' : '',
          option.value === model ? 'font-medium' : '',
        ]"
        @mousedown.prevent="pick(i)"
        @mousemove="option.disabled || (active = i)"
      >
        {{ option.label }}
      </li>
    </ul>
  </div>
</template>
