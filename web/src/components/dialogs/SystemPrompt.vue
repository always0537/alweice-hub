<script setup lang="ts">
// System prompt of Settings (PRD-65): what every conversation of an agent starts with. Which machine
// is `ui.machine`; the picker stays while the rest is mounted anew for each machine. A machine that
// cannot be asked says why instead; what is typed and not saved is there again once it can be.
import { computed, ref, useTemplateRef, watch } from 'vue'
import { insteadOfAgents } from '../../pluginView'
import { texts } from '../../texts'
import { ui } from '../../ui'
import MachinePicker from './MachinePicker.vue'
import PromptManager from './PromptManager.vue'

/** Whether this is all that is shown of Settings. */
const big = defineModel<boolean>('big', { required: true })

const notice = computed(() => insteadOfAgents(ui.machine))
watch([notice, () => ui.machine], () => (big.value = false))

const managerEl = useTemplateRef<InstanceType<typeof PromptManager>>('manager')
/** Escape was pressed: whether something here was closed with it. */
defineExpose({ escape: () => managerEl.value?.escape() ?? false })

/** Takes the place of the heading once enlarged: the tabs are gone then. */
const agent = ref<string | null>(null)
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
        {{ (big && agent) || texts.systemPrompt }}
      </h3>
      <div ref="actions" class="flex shrink-0 items-center gap-2" />
    </div>
    <MachinePicker v-show="!big" id="system-prompt-machine" class="shrink-0" />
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
      ref="manager"
      v-model:big="big"
      v-model:agent="agent"
      :machine="ui.machine"
      :actions="actionsEl"
    />
  </div>
</template>
