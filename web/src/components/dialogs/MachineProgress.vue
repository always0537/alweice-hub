<script setup lang="ts">
// The steps of a job adding a machine or installing its Hub again (PRD-33 acceptance 1), the
// one under way marked, those before it done. Only a job's latest event is kept, so a step the
// job skipped (no install when the Hub is already there) shows as done like the others before.
import { computed } from 'vue'
import type { MachineJob } from '../../machines'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'

const { job } = defineProps<{ job: MachineJob | undefined }>()

const STEPS = ['connect', 'system', 'install', 'hub'] as const

/** Which of STEPS is under way; STEPS.length once all are done. */
const current = computed(() => {
  if (job?.status === 'done') return STEPS.length
  // Connecting to the Hub it started is the same last step as starting it.
  const step = job?.step === 'connect_hub' ? 'hub' : job?.step
  const at = STEPS.indexOf(step as (typeof STEPS)[number])
  // No event yet: the job starts by connecting.
  return at === -1 ? 0 : at
})

const stateOf = (i: number) => (i < current.value ? 'done' : i === current.value ? 'current' : 'pending')
</script>

<template>
  <ol class="flex flex-col gap-1" data-test="machine-steps">
    <li
      v-for="(s, i) in STEPS"
      :key="s"
      class="flex items-center gap-2 text-[13px]"
      :class="stateOf(i) === 'pending' ? 'text-muted' : 'text-fg'"
      :aria-current="stateOf(i) === 'current' ? 'step' : undefined"
      data-test="machine-step"
      :data-state="stateOf(i)"
    >
      <span class="inline-grid size-4 shrink-0 place-items-center">
        <Icon v-if="stateOf(i) === 'done'" name="check" class="text-accent" />
        <span
          v-else-if="stateOf(i) === 'current'"
          class="size-2 animate-pulse rounded-full bg-accent"
        />
        <span v-else class="size-1.5 rounded-full bg-line-strong" />
      </span>
      {{ texts.addStep[s] }}
    </li>
  </ol>
</template>
