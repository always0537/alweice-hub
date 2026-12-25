<script setup lang="ts">
// The plugins dialog (PRD-53): the marketplaces the Hub on a machine knows, and the plugins they
// offer to its agents. Which machine is `ui.machine`, picked here once there is another one; the
// picker stays while the rest is mounted anew for each machine. A machine that cannot be asked
// says why instead, and is read once it can be.
import { computed, watch } from 'vue'
import { machineOf, machinesState } from '../../machines'
import { pluginsSupport } from '../../plugins'
import { insteadOfPlugins, machineNameOf } from '../../pluginView'
import { texts } from '../../texts'
import { ui } from '../../ui'
import Modal from '../ui/Modal.vue'
import Select, { type SelectOption } from '../ui/Select.vue'
import PluginManager from './PluginManager.vue'

const emit = defineEmits<{ close: [] }>()

const options = computed<SelectOption[]>(() => [
  { id: 'local', label: texts.localMachine },
  ...machinesState.list.map((view) => ({
    id: view.id,
    label: view.name,
    description: texts.machineState[view.state],
  })),
])

const view = computed(() => machineOf(ui.machine))
// Removed meanwhile.
watch(
  () => machinesState.loaded && ui.machine !== 'local' && view.value === null,
  (isGone) => {
    if (isGone) ui.machine = 'local'
  },
  { immediate: true },
)

const notice = computed(() => insteadOfPlugins(ui.machine, pluginsSupport(ui.machine)))
</script>

<template>
  <Modal :title="texts.plugins" wide @close="emit('close')">
    <div class="flex flex-col gap-3">
      <div v-if="machinesState.list.length > 0" data-test="plugins-machine">
        <span id="plugins-machine-label" class="sr-only">{{ texts.panelMachine }}</span>
        <Select
          id="plugins-machine"
          v-model="ui.machine"
          icon="server"
          labelledby="plugins-machine-label"
          :options="options"
        />
      </div>
      <p
        v-if="notice !== null"
        class="text-[13px] break-words text-muted"
        role="status"
        data-test="plugins-notice"
      >
        {{ notice }}
      </p>
      <PluginManager
        v-else
        :key="ui.machine"
        :machine="ui.machine"
        :machine-name="machineNameOf(ui.machine)"
      />
    </div>
  </Modal>
</template>
