<script setup lang="ts">
import { computed, ref, useTemplateRef, watch } from 'vue'
import { insteadOfAgents } from '../../pluginView'
import { texts } from '../../texts'
import { ui } from '../../ui'
import MachinePicker from './MachinePicker.vue'
import PromptManager from './PromptManager.vue'

const big = defineModel<boolean>('big', { required: true })

const notice = computed(() => insteadOfAgents(ui.machine))
watch([notice, () => ui.machine], () => (big.value = false))

const managerEl = useTemplateRef<InstanceType<typeof PromptManager>>('manager')
defineExpose({ escape: () => managerEl.value?.escape() ?? false })

const agent = ref<string | null>(null)
const actionsEl = useTemplateRef<HTMLElement>('actions')
</script>

<template>
  <!-- Takes the focus of a press on nothing: keys pressed outside do not reach the dialog. -->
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
