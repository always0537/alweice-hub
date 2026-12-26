<script setup lang="ts">
// Plugins of Settings (PRD-53): the marketplaces the Hub on a machine knows, and the plugins they
// offer to its agents. Which machine is `ui.machine`; the picker stays while the rest is mounted
// anew for each machine. A machine that cannot be asked says why instead, and is read once it can be.
import { computed } from 'vue'
import { pluginsSupport } from '../../plugins'
import { insteadOfPlugins, machineNameOf } from '../../pluginView'
import { ui } from '../../ui'
import MachinePicker from './MachinePicker.vue'
import PluginManager from './PluginManager.vue'

const notice = computed(() => insteadOfPlugins(ui.machine, pluginsSupport(ui.machine)))
</script>

<template>
  <div class="flex flex-col gap-3">
    <MachinePicker id="plugins-machine" />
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
</template>
