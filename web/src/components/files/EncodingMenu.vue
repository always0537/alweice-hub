<script setup lang="ts">
// The encoding a text file is shown in, and the list to read it again in another one
// (PRD-37 decision 32). An encoding the core found that is not on the list comes first on it.
import { computed, useId, useTemplateRef, watch } from 'vue'
import { ENCODINGS, encodingLabel } from '../../files/textDoc'
import { texts } from '../../texts'
import { useAnchoredPopover } from '../ui/anchoredPopover'

const { encoding, blocked } = defineProps<{
  encoding: string
  /** Why another one cannot be picked now. */
  blocked?: string
}>()
const emit = defineEmits<{ pick: [name: string] }>()

const panelId = `encoding-menu-${useId()}`
const buttonEl = useTemplateRef<HTMLButtonElement>('button')
const panelEl = useTemplateRef<HTMLDivElement>('panel')

/** Below the button, its right edge under the button's, inside the window. */
function placeFor(r: DOMRect): Record<string, string> {
  const width = Math.min(220, window.innerWidth - 16)
  const left = Math.max(8, Math.min(r.right - width, window.innerWidth - 8 - width))
  return {
    left: `${left}px`,
    top: `${r.bottom + 4}px`,
    width: `${width}px`,
    maxHeight: `${Math.max(120, window.innerHeight - r.bottom - 12)}px`,
  }
}

const { open, place, show, hide, onEscape, onFocusOut } = useAnchoredPopover(
  buttonEl,
  panelEl,
  placeFor,
)
function openMenu() {
  if (!blocked) void show()
}
defineExpose({ show: openMenu })
watch(
  () => blocked,
  (why) => {
    if (why) hide(false)
  },
)
const onKey = (e: KeyboardEvent) => void onEscape(e)

const options = computed(() =>
  ENCODINGS.includes(encoding) ? ENCODINGS : [encoding, ...ENCODINGS],
)

function pick(name: string) {
  hide(true)
  if (name !== encoding) emit('pick', name)
}
</script>

<template>
  <!-- `aria-disabled`, not `disabled`: a disabled button gets no pointer or focus to show why. -->
  <button
    ref="button"
    type="button"
    class="inline-flex h-6 shrink-0 items-center rounded-md px-1.5 text-[12px] text-muted transition-colors duration-100 not-aria-disabled:hover:bg-sunken not-aria-disabled:hover:text-fg aria-disabled:cursor-not-allowed aria-disabled:opacity-45"
    :class="open ? 'bg-sunken text-fg' : ''"
    :aria-label="texts.reopenWithEncoding"
    :data-tip="blocked ?? texts.reopenWithEncoding"
    :aria-disabled="blocked ? true : undefined"
    :aria-description="blocked"
    aria-haspopup="menu"
    :aria-expanded="open"
    :aria-controls="panelId"
    data-test="encoding"
    @click="open ? hide(true) : openMenu()"
    @keydown="onKey"
  >
    {{ encodingLabel(encoding) }}
  </button>
  <div
    :id="panelId"
    ref="panel"
    popover="manual"
    role="menu"
    tabindex="-1"
    :aria-label="texts.reopenWithEncoding"
    class="scroll-thin fixed inset-auto m-0 hidden flex-col overflow-y-auto rounded-lg border border-line bg-surface py-1 text-[13px] text-fg shadow-md outline-none open:flex"
    :style="place"
    data-test="encoding-menu"
    @keydown="onKey"
    @focusout="onFocusOut"
  >
    <p class="px-3 py-1.5 text-[12px] text-muted">{{ texts.reopenWithEncoding }}</p>
    <button
      v-for="name in options"
      :key="name"
      type="button"
      role="menuitemradio"
      :aria-checked="name === encoding"
      class="mx-1 rounded-md px-2 py-1.5 text-left hover:bg-surface-hover"
      :class="name === encoding ? 'bg-sunken' : ''"
      data-test="encoding-option"
      @click="pick(name)"
    >
      {{ encodingLabel(name) }}
    </button>
  </div>
</template>
