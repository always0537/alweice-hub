<script setup lang="ts">
// Plugins of Settings (PRD-53, PRD-64): the marketplaces the Hub on a machine knows, the plugins they
// offer to its agents, and what the agents have beside those. Which machine is `ui.machine`; the
// picker stays while the rest is mounted anew for each machine. A machine that cannot be asked says
// why instead, and is read once it can be.
import { computed } from 'vue'
import { pluginsSupport } from '../../plugins'
import { insteadOfPlugins, machineNameOf } from '../../pluginView'
import { texts } from '../../texts'
import { ui } from '../../ui'
import MachinePicker from './MachinePicker.vue'
import PluginManager from './PluginManager.vue'

const notice = computed(() =>
  insteadOfPlugins(ui.machine, pluginsSupport(ui.machine, 'plugin-settings')),
)
</script>

<template>
  <div class="flex flex-col gap-3">
    <MachinePicker id="plugins-machine" />
    <template v-if="notice !== null">
      <h3 class="text-[15px] font-semibold" data-test="settings-heading">{{ texts.plugins }}</h3>
      <p class="text-[13px] break-words text-muted" role="status" data-test="plugins-notice">
        {{ notice }}
      </p>
    </template>
    <PluginManager
      v-else
      :key="ui.machine"
      :machine="ui.machine"
      :machine-name="machineNameOf(ui.machine)"
    >
      <h3 class="text-[15px] font-semibold" data-test="settings-heading">{{ texts.plugins }}</h3>
    </PluginManager>
  </div>
</template>
