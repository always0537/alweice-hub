<script setup lang="ts">
import { computed, ref, shallowRef, useId, useTemplateRef } from 'vue'
import { changeTerminal, type MachineId, reasonOf } from '../../api'
import { endTerminal, terminalOf } from '../../terminals'
import { texts } from '../../texts'
import { useAnchoredPopover } from '../ui/anchoredPopover'
import Icon from '../ui/Icon.vue'
import EndTerminal from './EndTerminal.vue'

const { machine, id } = defineProps<{ machine: MachineId; id: string }>()
const emit = defineEmits<{ rename: [] }>()

const WIDTH = 220
const panelId = `terminal-options-${useId()}`
const button = useTemplateRef<HTMLButtonElement>('button')
const panel = useTemplateRef<HTMLElement>('panel')

const placeFor = ({ right, bottom }: DOMRect) => ({
  left: `${Math.max(8, right - WIDTH)}px`,
  top: `${bottom + 4}px`,
  width: `${WIDTH}px`,
})
const { open, place, show, hide, onEscape, onFocusOut } = useAnchoredPopover(button, panel, placeFor)
const onKey = (e: KeyboardEvent) => void onEscape(e)

const terminal = computed(() => terminalOf(machine, id))
const isPinned = computed(() => (terminal.value?.pinnedAt ?? null) !== null)
const isBusy = ref(false)
const error = ref('')
const running = shallowRef<string[] | null>(null)

function toggleMenu(): void {
  error.value = ''
  if (open.value) hide(true)
  else void show()
}

function rename(): void {
  hide(false)
  emit('rename')
}

async function run(act: () => Promise<unknown>): Promise<void> {
  isBusy.value = true
  error.value = ''
  try {
    await act()
    hide(true)
  } catch (e) {
    error.value = reasonOf(e)
  } finally {
    isBusy.value = false
  }
}

const togglePin = () => run(() => changeTerminal(machine, id, { pinned: !isPinned.value }))

const end = () =>
  run(async () => {
    const ended = await endTerminal(machine, id, false)
    if (ended !== 'ended') running.value = ended.busy
  })

const item =
  'flex min-h-10 items-center rounded-md px-3 text-left hover:bg-surface-hover focus-visible:bg-surface-hover disabled:opacity-45'
</script>

<template>
  <button
    ref="button"
    type="button"
    class="inline-grid size-10 shrink-0 place-items-center rounded-md text-muted transition-colors duration-100 hover:bg-sunken hover:text-fg"
    :class="open ? 'bg-sunken text-fg' : ''"
    :aria-label="texts.terminalOptions"
    aria-haspopup="dialog"
    :aria-expanded="open"
    :aria-controls="panelId"
    data-test="terminal-options"
    @click="toggleMenu"
    @keydown="onKey"
  >
    <Icon name="more" />
  </button>
  <div
    :id="panelId"
    ref="panel"
    popover="manual"
    role="dialog"
    tabindex="-1"
    :aria-label="texts.terminalOptions"
    class="fixed inset-auto m-0 hidden flex-col rounded-lg border border-line bg-surface p-1 text-[14px] text-fg shadow-md outline-none open:flex"
    :style="place"
    data-test="terminal-options-menu"
    @keydown="onKey"
    @focusout="onFocusOut"
  >
    <button type="button" :class="item" :disabled="isBusy" data-test="terminal-rename" @click="rename">
      {{ texts.rename }}
    </button>
    <button type="button" :class="item" :disabled="isBusy" data-test="terminal-pin" @click="togglePin">
      {{ isPinned ? texts.unpin : texts.pin }}
    </button>
    <button type="button" :class="item" :disabled="isBusy" data-test="terminal-end" @click="end">
      {{ texts.end }}
    </button>
    <p
      v-if="error"
      class="px-3 py-2 text-[13px] break-words text-error"
      role="alert"
      data-test="terminal-options-error"
    >
      {{ error }}
    </p>
  </div>
  <EndTerminal
    v-if="running"
    :machine="machine"
    :id="id"
    :name="terminal?.name ?? texts.terminal"
    :programs="running"
    @close="running = null"
  />
</template>
