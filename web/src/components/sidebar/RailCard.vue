<script setup lang="ts">
import { computed, ref, useTemplateRef } from 'vue'
import type { RouteLocationRaw } from 'vue-router'
import { ApiError, Unreachable, type MachineId } from '../../api'
import type { SessionStatus } from '../../sessions'
import { texts } from '../../texts'
import { ago } from '../../time'
import { useRename, type Names } from '../../useRename'
import Icon from '../ui/Icon.vue'
import RenameField from '../ui/RenameField.vue'
import StatusMark from '../ui/StatusMark.vue'

const {
  id,
  machine,
  status,
  selected,
  canPin,
  pinned,
  savePin,
  names = undefined,
  closeError = '',
  draggable = undefined,
} = defineProps<{
  kind: 'session' | 'terminal'
  id: string
  machine: MachineId
  to: RouteLocationRaw
  title: string
  name: string
  placeholder: string
  state: string
  status: SessionStatus
  usedAt: number
  now: number
  selected: boolean
  dimmed: boolean
  canPin: boolean
  pinned: boolean
  savePin: (pinned: boolean) => Promise<unknown>
  names?: Names
  closeLabel: string
  closing?: boolean
  closeError?: string
  draggable?: boolean
}>()
const emit = defineEmits<{ open: []; close: []; drag: [DragEvent] }>()
defineSlots<{ mark?(): unknown; line(): unknown; corner?(): unknown; default?(): unknown }>()

function open(e: MouseEvent) {
  if (e.button !== 0 || e.ctrlKey || e.shiftKey || e.altKey || e.metaKey) return
  e.preventDefault()
  emit('open')
}

const pinning = ref(false)
const pinError = ref('')

async function togglePin() {
  pinError.value = ''
  pinning.value = true
  try {
    await savePin(!pinned)
  } catch (e) {
    if (e instanceof ApiError) pinError.value = e.message
    else if (!(e instanceof Unreachable)) throw e
  } finally {
    pinning.value = false
  }
}

const renameButton = useTemplateRef<HTMLButtonElement>('renameButton')
const rename = useRename(
  () => id,
  () => renameButton.value,
  () => machine,
  () => names,
)
const { editing: renaming, busy: renameBusy, error: renameError } = rename

const cardClass = computed(() => {
  if (selected) return 'border-accent bg-accent-tint shadow-[inset_3px_0_0_var(--accent)]'
  if (status === 'waiting') return 'border-waiting-border bg-rail-raise hover:border-waiting'
  return 'border-rail-line hover:border-line-strong hover:bg-rail-raise'
})

const titleClass = computed(() => {
  if (selected) return 'font-medium text-rail-fg'
  if (status === 'waiting') return 'font-medium text-rail-waiting-fg'
  if (status === 'ended') return 'text-rail-faint'
  return 'text-rail-fg'
})

const btn =
  'absolute top-1.5 grid size-6 place-items-center rounded-md text-rail-muted hover:bg-rail-active disabled:cursor-wait'
const onHover =
  'opacity-0 group-focus-within:opacity-100 group-hover:opacity-100 focus-visible:opacity-100 max-md:opacity-100'
</script>

<template>
  <li class="group relative" :class="dimmed ? 'opacity-55' : ''" :data-offline="dimmed || undefined">
    <RouterLink
      :to="to"
      class="flex w-full flex-col gap-1 rounded-lg border px-2.5 py-2 text-left text-[13px] transition-colors duration-100 motion-reduce:transition-none"
      :class="cardClass"
      :aria-current="selected ? 'page' : undefined"
      :data-state="state"
      :data-status="status"
      :data-test="kind"
      :draggable="draggable"
      @click.capture="open"
      @dragstart="emit('drag', $event)"
    >
      <span class="flex w-full items-center gap-2">
        <StatusMark :status="status" />
        <slot name="mark" />
        <span class="min-w-0 flex-1 truncate" :class="titleClass" :data-test="`${kind}-title`">{{
          title
        }}</span>
        <span
          class="min-w-10 shrink-0 text-right font-mono text-[11px] text-rail-faint group-focus-within:invisible group-hover:invisible md:group-focus-within:mr-[1.625rem] md:group-hover:mr-[1.625rem]"
          :class="[
            canPin ? 'max-md:mr-[4.625rem]' : 'max-md:mr-[3rem]',
            pinned ? 'mr-6' : '',
            renaming ? 'invisible' : '',
          ]"
          :data-test="`${kind}-time`"
          >{{ ago(usedAt, now) }}</span
        >
      </span>
      <span
        class="flex w-full min-w-0 items-center gap-1.5 pl-[18px] text-[11.5px] text-rail-muted"
        :class="$slots.corner ? 'pr-5' : ''"
      >
        <slot name="line" />
      </span>
    </RouterLink>
    <slot name="corner" />
    <RenameField
      v-if="renaming"
      class="absolute top-1.5 right-[5.125rem] left-[calc(0.625rem+1px+18px)] h-6 rounded-md border border-line-strong bg-rail-raise px-1.5 text-[13px] text-rail-fg focus:border-accent focus:outline-none"
      :value="name"
      :placeholder="placeholder"
      :busy="renameBusy"
      @save="rename.save"
      @cancel="rename.cancel"
    />
    <button
      ref="renameButton"
      type="button"
      :class="[btn, onHover, canPin ? 'right-[3.625rem]' : 'right-8', 'hover:text-rail-fg']"
      :aria-label="texts.rename"
      :data-tip="texts.rename"
      :disabled="renameBusy"
      :data-test="`rename-${kind}`"
      @click="rename.start"
    >
      <Icon name="pencil" :size="13" />
    </button>
    <button
      type="button"
      :class="[btn, onHover, canPin ? 'right-8' : 'right-1.5', 'hover:text-error']"
      :aria-label="closeLabel"
      :data-tip="closeLabel"
      :disabled="closing"
      :data-test="`delete-${kind}`"
      @click="emit('close')"
    >
      <Icon name="close" :size="13" />
    </button>
    <button
      v-if="canPin"
      type="button"
      :class="[btn, pinned ? 'text-rail-fg' : onHover, 'right-1.5 hover:text-rail-fg']"
      :aria-label="pinned ? texts.unpin : texts.pin"
      :data-tip="pinned ? texts.unpin : texts.pin"
      :disabled="pinning"
      :data-test="`pin-${kind}`"
      @click="togglePin"
    >
      <Icon :name="pinned ? 'pinFilled' : 'pin'" :size="13" />
    </button>
    <p
      v-if="pinError"
      class="px-2.5 pt-1 text-[11.5px] text-error"
      role="alert"
      data-test="pin-error"
    >
      {{ pinError }}
    </p>
    <p
      v-if="renameError"
      class="px-2.5 pt-1 text-[11.5px] text-error"
      role="alert"
      data-test="rename-error"
    >
      {{ renameError }}
    </p>
    <p
      v-if="closeError"
      class="px-2.5 pt-1 text-[11.5px] break-words text-error"
      role="alert"
      data-test="close-error"
    >
      {{ closeError }}
    </p>
    <slot />
  </li>
</template>
