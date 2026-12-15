<script setup lang="ts">
// A working folder field with the folders the agent used last under it (PRD-36): each as its name
// over the folder it is in. The focus stays in the field the whole time (it is the combobox, the
// list the listbox it controls), which is why this does not use `anchoredPopover.ts` or `Select`:
// both move the focus into what they open. The list opens on focus, on a click or on ↓, never
// empty and never read-only; nothing is selected when it opens, so Enter alone does not pick the
// first one: ↓ and ↑ select, Enter picks the selected one or, with none, asks to list
// (`enter`).
// While what is typed is what changed the field last, only the folders containing it (any case)
// are shown; filled in from outside or picked, all are. The list is a popover, so the dialog
// can't clip it; whether it is open is kept here, not read from :popover-open.
import { computed, onBeforeUnmount, ref, useTemplateRef, watch } from 'vue'
import { splitFolder } from '../../paths'
import { texts } from '../../texts'

const {
  modelValue,
  folders,
  readonly = false,
  id,
  placeholder,
} = defineProps<{
  modelValue: string
  folders: string[]
  readonly?: boolean
  id: string
  placeholder?: string
}>()
const emit = defineEmits<{
  'update:modelValue': [value: string]
  /** Typed in the field. */
  input: []
  /** A folder picked from the list; after `update:modelValue`. */
  pick: [path: string]
  /** The field's own `change`. */
  change: []
  /** Enter with no folder of the list selected. */
  enter: []
}>()

const inputEl = useTemplateRef<HTMLInputElement>('input')
const listEl = useTemplateRef<HTMLUListElement>('list')
const open = ref(false)
// The selected option; -1 for none.
const active = ref(-1)
const place = ref<Record<string, string>>({})
// What was typed, while the last change of the field was typing; `null` otherwise.
const typed = ref<string | null>(null)

const listId = `${id}-list`
const optionId = (i: number) => `${id}-option-${i}`

const shown = computed(() => {
  const query = typed.value
  if (query === null) return folders
  const lower = query.toLowerCase()
  return folders.filter((f) => f.toLowerCase().includes(lower))
})
const rows = computed(() => shown.value.map((path) => ({ path, ...splitFolder(path) })))
// A whole path typed, the only one left: the list would only hide what is under the field.
const canOpen = computed(
  () =>
    !readonly &&
    shown.value.length > 0 &&
    !(typed.value !== null && shown.value.length === 1 && shown.value[0] === typed.value),
)
const activeId = computed(() =>
  open.value && active.value >= 0 ? optionId(active.value) : undefined,
)

// Filled in from outside (a new agent's folder, the folder picker): all of them again.
watch(
  () => modelValue,
  (value) => {
    if (value !== typed.value) typed.value = null
  },
)
watch(shown, () => (active.value = -1))
watch(canOpen, (can) => can || hide())

function position() {
  const r = inputEl.value!.getBoundingClientRect()
  // The visual viewport: a phone's keyboard covers the bottom of the window without making
  // `innerHeight` smaller.
  const vv = window.visualViewport
  const top0 = vv ? vv.offsetTop : 0
  const bottom0 = vv ? vv.offsetTop + vv.height : window.innerHeight
  const below = bottom0 - r.bottom - 8
  const above = r.top - top0 - 8
  const down = below >= 200 || below >= above
  place.value = {
    left: `${r.left}px`,
    width: `${r.width}px`,
    maxHeight: `${Math.min(320, down ? below : above)}px`,
    ...(down ? { top: `${r.bottom + 4}px` } : { bottom: `${window.innerHeight - r.top + 4}px` }),
  }
}

function show() {
  if (open.value || !canOpen.value) return
  active.value = -1
  position()
  open.value = true
  listEl.value?.showPopover()
}

function hide() {
  if (!open.value) return
  open.value = false
  active.value = -1
  listEl.value?.hidePopover()
}

function pick(path: string) {
  typed.value = null
  hide()
  emit('update:modelValue', path)
  emit('pick', path)
}

function onInput(e: Event) {
  const value = (e.target as HTMLInputElement).value
  typed.value = value
  active.value = -1
  emit('update:modelValue', value)
  emit('input')
  if (canOpen.value) show()
  else hide()
}

function onKey(e: KeyboardEvent) {
  if (e.isComposing) return
  const count = shown.value.length
  switch (e.key) {
    case 'ArrowDown':
      if (!open.value) {
        if (!canOpen.value) return
        show()
      } else {
        active.value = active.value + 1 >= count ? 0 : active.value + 1
        scrollActive()
      }
      e.preventDefault()
      break
    case 'ArrowUp':
      if (!open.value) return
      active.value = active.value <= 0 ? count - 1 : active.value - 1
      scrollActive()
      e.preventDefault()
      break
    case 'Enter': {
      // The field is in a form: Enter would also send it, starting the conversation.
      e.preventDefault()
      const path = open.value ? shown.value[active.value] : undefined
      if (path !== undefined) {
        pick(path)
      } else {
        hide()
        emit('enter')
      }
      break
    }
    case 'Escape':
      if (!open.value) return
      // Closes only the list: the dialog closes on Escape's default action, not on the event
      // reaching it, so both are stopped.
      e.preventDefault()
      e.stopPropagation()
      hide()
      break
    case 'Tab':
      hide()
      break
  }
}

function scrollActive() {
  document.getElementById(optionId(active.value))?.scrollIntoView({ block: 'nearest' })
}

// The list is placed where the field was; once a box the field is in (the dialog's body) scrolls,
// it would float away, so it closes. The list itself scrolling is fine. A resize moves it instead:
// a phone's keyboard coming up on focus resizes the visual viewport, and closing then would close
// the list as it opens.
function onScroll(e: Event) {
  if (!open.value) return
  if (e.target instanceof Node && inputEl.value && !e.target.contains(inputEl.value)) return
  hide()
}
function onResize() {
  if (open.value) position()
}
const viewport = window.visualViewport
window.addEventListener('scroll', onScroll, true)
window.addEventListener('resize', onResize)
viewport?.addEventListener('resize', onResize)
viewport?.addEventListener('scroll', onResize)
onBeforeUnmount(() => {
  window.removeEventListener('scroll', onScroll, true)
  window.removeEventListener('resize', onResize)
  viewport?.removeEventListener('resize', onResize)
  viewport?.removeEventListener('scroll', onResize)
})
</script>

<template>
  <div class="min-w-0 flex-1">
    <input
      :id="id"
      ref="input"
      :value="modelValue"
      class="h-9 w-full min-w-0 rounded-lg border border-line bg-bg px-3 font-mono text-[13px] text-fg placeholder:text-faint focus:border-accent focus:outline-none read-only:bg-sunken read-only:text-fg-2"
      :placeholder="placeholder"
      :readonly="readonly"
      spellcheck="false"
      autocomplete="off"
      role="combobox"
      aria-autocomplete="list"
      :aria-expanded="open"
      :aria-controls="listId"
      :aria-activedescendant="activeId"
      @input="onInput"
      @change="emit('change')"
      @focus="show"
      @click="show"
      @blur="hide"
      @keydown="onKey"
    />
    <ul
      :id="listId"
      ref="list"
      popover="manual"
      role="listbox"
      :aria-label="texts.recentFolders"
      class="scroll-thin fixed inset-auto m-0 overflow-y-auto rounded-lg border border-line bg-surface p-1 text-fg shadow-md outline-none"
      :style="place"
      @mousedown.prevent
    >
      <li
        v-for="(row, i) in rows"
        :id="optionId(i)"
        :key="row.path"
        role="option"
        :aria-selected="i === active"
        class="flex min-w-0 cursor-pointer flex-col rounded-md px-2.5 py-1.5 hover:bg-surface-hover"
        :class="i === active ? 'bg-surface-hover' : ''"
        data-test="recent-folder"
        @mousedown.prevent="pick(row.path)"
      >
        <span class="truncate font-mono text-[13px]" data-test="recent-folder-name">{{
          row.name
        }}</span>
        <span
          v-if="row.parent"
          class="truncate font-mono text-xs text-muted"
          data-test="recent-folder-parent"
          >{{ row.parent }}</span
        >
      </li>
    </ul>
  </div>
</template>
