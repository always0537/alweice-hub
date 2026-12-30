<script setup lang="ts">
// The switches of a row of Plugins or Services: one for each agent, or for each kind of agent in a
// project, all of one width and in the same place in every row, three to a line. In a narrow page
// they share the width of the row, as many to a line as fit. The widths leave room for a name of
// eight letters, or for the name of a kind.
import { computed } from 'vue'
import ToggleChip from '../ui/ToggleChip.vue'

export interface SwitchView {
  /** Of the agent, or the kind. */
  id: string
  name: string
  /** `null`: not known, or not the same in all agents of the kind. */
  isOn: boolean | null
  busy: boolean
  /** Why it takes no press, or is neither on nor off. */
  why?: string | null
  offLimits?: boolean
  /** Shows a dot; this is what to call it instead, for those who cannot see it. */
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
  /** They are for kinds of agents. */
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
