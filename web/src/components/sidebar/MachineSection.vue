<script setup lang="ts">
import { computed } from 'vue'
import type { MachineId, MachineView } from '../../api'
import { sessionsOf, type SessionStatus } from '../../sessions'
import { texts } from '../../texts'
import { openAgentSettings } from '../../ui'
import MachineRow from './MachineRow.vue'

const { machine, view } = defineProps<{
  machine: MachineId
  view: MachineView | null
  collapsed: boolean
  count: number
  worst: SessionStatus | null
}>()
const emit = defineEmits<{ toggle: [] }>()

const noReadyAgent = computed(() => {
  if (view === null || view.state !== 'connected' || !view.compatible) return false
  const agents = sessionsOf(machine).agents
  return agents !== null && !agents.some((a) => a.status === 'ok')
})
</script>

<template>
  <section class="mt-2" :data-machine="machine" data-test="rail-machine">
    <MachineRow
      :machine="machine"
      :view="view"
      :collapsed="collapsed"
      :count="count"
      :worst="worst"
      @toggle="emit('toggle')"
    />
    <template v-if="!collapsed">
      <p
        v-for="(w, i) in view?.warnings ?? []"
        :key="i"
        class="mx-1 mb-1 rounded-md bg-waiting-tint px-2 py-1.5 text-[11.5px] text-waiting-ink"
        data-test="rail-machine-warning"
      >
        {{ texts.machineWarning(w) }}
      </p>
      <div
        v-if="noReadyAgent"
        class="mx-1 mb-1 flex flex-col items-start gap-1.5 rounded-md bg-rail-raise px-2 py-1.5 text-[11.5px] text-rail-muted"
        data-test="rail-machine-no-agent"
      >
        <p>{{ texts.noReadyAgentOnMachine }}</p>
        <button
          type="button"
          class="h-6 rounded-md border border-rail-line px-2 font-medium text-rail-fg hover:bg-rail-active"
          data-test="rail-machine-register-agent"
          @click="openAgentSettings(machine)"
        >
          {{ texts.registerAgent }}
        </button>
      </div>
      <slot />
    </template>
  </section>
</template>
