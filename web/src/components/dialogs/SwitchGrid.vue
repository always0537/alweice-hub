<script setup lang="ts">
import { computed } from 'vue'
import ToggleChip from '../ui/ToggleChip.vue'

export interface SwitchView {
  id: string
  name: string
  isOn: boolean | null
  busy: boolean
  why?: string | null
  offLimits?: boolean
  mark?: string | null
}

const {
  of,
  label,
  switches,
  kinds = false,
} = defineProps<{
  of: 'plugin' | 'service'
  label: string
  switches: SwitchView[]
  kinds?: boolean
}>()
const emit = defineEmits<{ change: [id: string, on: boolean] }>()

const PER_LINE = 3
const columns = computed(() => Math.min(switches.length, PER_LINE))
const one = computed(() => `${of}-${kinds ? 'kind' : 'agent'}`)
</script>

<template>
  <ul
    :aria-label="label"
    class="grid grid-cols-[repeat(auto-fit,minmax(min(100%,112px),1fr))] gap-1.5"
    :class="
      kinds
        ? '@min-[341px]:grid-cols-[repeat(auto-fit,minmax(132px,1fr))] @min-[640px]:grid-cols-[repeat(var(--columns),156px)]'
        : '@min-[640px]:grid-cols-[repeat(var(--columns),110px)]'
    "
    :style="{ '--columns': columns }"
    :data-test="`${one}s`"
  >
    <li
      v-for="view in switches"
      :key="view.id"
      class="flex min-w-0"
      :data-test="one"
      :data-id="kinds ? undefined : view.id"
      :data-kind="kinds ? view.id : undefined"
    >
      <ToggleChip
        class="w-full @max-[340px]:gap-1 @max-[340px]:text-xs"
        :class="kinds ? 'px-2!' : '@min-[640px]:px-[7px] @max-[340px]:px-1'"
        :on="view.isOn"
        :label="view.name"
        :marked="view.mark"
        :why="view.why"
        :busy="view.busy"
        :off-limits="view.offLimits"
        :turns-on="kinds"
        @change="emit('change', view.id, $event)"
      />
    </li>
  </ul>
</template>
