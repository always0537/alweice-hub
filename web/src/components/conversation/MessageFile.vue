<script setup lang="ts">
// A file named in a message (PRD-70), being written or sent: its name, which opens it in a tab, on
// the conversation's machine. The full path shows with the pointer or the focus on it.
import { computed, inject } from 'vue'
import { fileNameOf } from '../../messageFiles'
import { partKey } from '../../workspace/partContext'
import { openFile } from '../../workspace/tabs'
import Icon from '../ui/Icon.vue'
import { useMachine } from './machine'

const props = defineProps<{
  path: string
  /** Whether search in the conversation looks at the name. */
  searched?: boolean
}>()

const machine = useMachine()
const part = inject(partKey, null)
const name = computed(() => fileNameOf(props.path))
</script>

<template>
  <span
    class="inline-flex h-8 max-w-full min-w-0 items-center rounded-lg border border-line bg-sunken text-[13px] text-fg"
  >
    <button
      type="button"
      class="flex h-full min-w-0 items-center gap-1.5 rounded-lg px-2 hover:underline focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none"
      :data-tip="path"
      data-test="message-file"
      @click="openFile(machine, path, undefined, part ?? undefined)"
    >
      <Icon name="file" :size="14" class="text-muted" />
      <span class="max-w-[260px] min-w-0 truncate" :data-find="searched ? '' : undefined">{{ name }}</span>
    </button>
    <slot />
  </span>
</template>
