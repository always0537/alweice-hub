<script setup lang="ts">
// An installed plugin as the project has it: a switch, whether that is the default or set for the
// project, and why it cannot be switched. What is set can be taken back all the same. The switch
// shows what the core said last; a press only shows as going on until it answered.
import { computed, nextTick, useTemplateRef, watch } from 'vue'
import { useKeptFocus } from '../../keptFocus'
import type { PluginAgent } from '../../plugins'
import { waitingButton } from '../../pluginView'
import type { PluginChange, ProjectPlugin } from '../../projectPlugins'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Switch from '../ui/Switch.vue'
import PluginDescription from './PluginDescription.vue'

const { plugin, agent, hasProject, change } = defineProps<{
  plugin: ProjectPlugin
  agent: PluginAgent
  hasProject: boolean
  change: PluginChange | undefined
}>()
const emit = defineEmits<{ change: [on: boolean | null] }>()

const rowEl = useTemplateRef<HTMLElement>('row')
useKeptFocus(rowEl)

const isOn = computed(() => {
  if (plugin.blocked !== null) return false
  return plugin.set ?? plugin.default === 'on'
})
const canSwitch = computed(() => hasProject && plugin.blocked === null)
const busy = computed(() => change?.busy ?? false)

const why = computed(() => {
  switch (plugin.blocked) {
    case 'unavailable':
      return texts.pluginAgentUnavailable(agent.name, agent.reason)
    case 'unknown':
      return texts.pluginAgentUnavailable(agent.name, agent.error)
    case 'outside':
      return texts.pluginOutside
    case 'cant_use':
      return texts.pluginCantUse(agent.name)
    case 'not_installed':
      return texts.projectPluginNotInstalled
    case 'off_in_agent':
      return texts.projectPluginOffInAgent
    case 'excluded':
      return texts.projectPluginExcluded
    case 'unreadable':
      return texts.projectPluginUnreadable
    default:
      return null
  }
})

const switchEl = useTemplateRef<InstanceType<typeof Switch>>('switch')
const useDefaultEl = useTemplateRef<InstanceType<typeof Btn>>('useDefault')
watch(
  () => plugin.set === null,
  async (isDefault) => {
    const button: Element | undefined = useDefaultEl.value?.$el
    if (!isDefault || button === undefined || button !== document.activeElement) return
    await nextTick()
    // Disabled, it takes no focus, and the row does.
    switchEl.value?.$el.focus()
  },
)
</script>

<template>
  <li
    ref="row"
    tabindex="-1"
    class="flex flex-col gap-1.5 px-3.5 py-2.5 outline-none"
    :aria-label="plugin.name"
    data-test="project-plugin"
    :data-name="plugin.name"
  >
    <div class="flex items-start gap-3">
      <div class="min-w-0 flex-1">
        <p class="text-[14px] font-medium break-words" data-test="plugin-name">{{ plugin.name }}</p>
        <p v-if="plugin.version" class="text-xs break-words text-muted" data-test="plugin-version">
          {{ plugin.version }}
        </p>
      </div>
      <Switch
        ref="switch"
        :on="isOn"
        :label="plugin.name"
        :disabled="!canSwitch"
        :busy="busy"
        @change="emit('change', $event)"
      />
    </div>
    <PluginDescription v-if="plugin.description" :text="plugin.description" />
    <div v-if="hasProject" class="flex flex-wrap items-center gap-x-2 text-xs text-fg-2">
      <span data-test="plugin-setting">{{
        plugin.set === null ? texts.projectPluginDefault : texts.projectPluginSet
      }}</span>
      <Btn
        v-if="plugin.set !== null"
        ref="useDefault"
        size="sm"
        variant="quiet"
        :class="waitingButton"
        :aria-disabled="busy || undefined"
        data-test="plugin-use-default"
        @click="!busy && emit('change', null)"
      >
        {{ texts.projectPluginUseDefault }}
      </Btn>
    </div>
    <p v-if="why" class="text-xs break-words whitespace-pre-line text-fg-2" data-test="plugin-why">
      {{ why }}
    </p>
    <p
      v-if="change?.error"
      class="text-xs break-words whitespace-pre-line text-error"
      role="alert"
      data-test="plugin-failure"
    >
      {{ texts.projectPluginNotSaved(change.error) }}
    </p>
  </li>
</template>
