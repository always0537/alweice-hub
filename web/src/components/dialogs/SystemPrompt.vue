<script setup lang="ts">
// System prompt of Settings (PRD-65): what every conversation of an agent starts with. Which machine
// is `ui.machine`; the picker stays while the rest is mounted anew for each machine. A machine that
// cannot be asked says why instead; what is typed and not saved is there again once it can be.
import { computed, useTemplateRef } from 'vue'
import { insteadOfAgents } from '../../pluginView'
import { texts } from '../../texts'
import { ui } from '../../ui'
import MachinePicker from './MachinePicker.vue'
import PromptManager from './PromptManager.vue'

const notice = computed(() => insteadOfAgents(ui.machine))
/** Where the manager puts its buttons: beside the heading, above the picker. */
const actionsEl = useTemplateRef<HTMLElement>('actions')
</script>

<template>
  <!-- Takes the focus of a press on nothing: keys pressed outside the dialog would not reach it. -->
  <div
    tabindex="-1"
    class="flex min-h-0 min-w-0 flex-1 flex-col gap-[9px] outline-none"
    data-test="system-prompt"
  >
    <div class="flex min-h-[34px] shrink-0 items-center gap-2">
      <h3 class="min-w-0 flex-1 truncate text-[15px] font-semibold" data-test="settings-heading">
        {{ texts.systemPrompt }}
      </h3>
      <div ref="actions" class="flex shrink-0 items-center gap-2" />
    </div>
    <MachinePicker id="system-prompt-machine" class="shrink-0" />
    <p
      v-if="notice !== null"
      class="text-[13px] break-words text-muted"
      role="status"
      data-test="system-prompt-notice"
    >
      {{ notice }}
    </p>
    <PromptManager
      v-else-if="actionsEl"
      :key="ui.machine"
      :machine="ui.machine"
      :actions="actionsEl"
    />
  </div>
</template>
