<script setup lang="ts">
// Which machine Agents, System prompt, Plugins, Services or Variables of Settings is about:
// `ui.machine`, picked here once there is another machine.
import { computed } from 'vue'
import { machinesState } from '../../machines'
import { texts } from '../../texts'
import { ui } from '../../ui'
import Select, { type SelectOption } from '../ui/Select.vue'

const { id } = defineProps<{ id: string }>()

const options = computed<SelectOption[]>(() => [
  { id: 'local', label: texts.localMachine },
  ...machinesState.list.map((view) => ({
    id: view.id,
    label: view.name,
    description: texts.machineState[view.state],
  })),
])
</script>

<template>
  <div v-if="machinesState.list.length > 0" :data-test="id">
    <span :id="`${id}-label`" class="sr-only">{{ texts.panelMachine }}</span>
    <Select
      :id="id"
      v-model="ui.machine"
      icon="server"
      :labelledby="`${id}-label`"
      :options="options"
    />
  </div>
</template>
