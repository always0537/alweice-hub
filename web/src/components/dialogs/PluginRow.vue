<script setup lang="ts">
// A plugin a marketplace offers, or one that is installed.
import { computed } from 'vue'
import { agentNote, installChoice, type PluginsContext } from '../../pluginView'
import type { Plugin } from '../../plugins'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'

const { plugin, context } = defineProps<{ plugin: Plugin; context: PluginsContext }>()

const agents = computed(() => context.followed.state.list?.agents ?? [])

/** The version and what is in it, as far as that is known. */
const facts = computed(() =>
  [
    plugin.version,
    plugin.skills ? texts.pluginSkills(plugin.skills) : null,
    plugin.mcpServers ? texts.pluginMcpServers(plugin.mcpServers) : null,
  ]
    .filter((fact) => fact !== null)
    .join(' · '),
)

/** `null` when it is installed: `install` is then about the marketplace's, not about this one. */
const choice = computed(() => (plugin.installed ? null : installChoice(plugin, agents.value)))
const isWhy = computed(() => choice.value?.button === 'disabled')
const notes = computed(() =>
  plugin.installed
    ? []
    : agents.value
        .map((agent) => ({ id: agent.id, text: agentNote(plugin, agent, isWhy.value) }))
        .filter((note) => note.text !== null),
)
</script>

<template>
  <li
    class="flex flex-col gap-2 px-3.5 py-2.5"
    :aria-label="plugin.name"
    data-test="plugin"
    :data-name="plugin.name"
    :data-marketplace="plugin.marketplace"
  >
    <div class="flex items-start gap-3">
      <div class="min-w-0 flex-1">
        <p class="text-[14px] font-medium break-words" data-test="plugin-name">{{ plugin.name }}</p>
        <p v-if="facts" class="text-xs break-words text-muted" data-test="plugin-facts">
          {{ facts }}
        </p>
        <p
          v-if="choice && plugin.install === 'unchecked'"
          class="text-xs text-muted"
          data-test="plugin-unchecked"
        >
          {{ texts.pluginNotChecked }}
        </p>
      </div>
      <Btn
        v-if="choice && choice.button !== 'none'"
        size="sm"
        :disabled="choice.button === 'disabled'"
        data-test="plugin-install"
      >
        {{ texts.installPlugin }}
      </Btn>
    </div>
    <p
      v-if="plugin.description"
      class="text-[13px] break-words whitespace-pre-line text-fg-2"
      data-test="plugin-description"
    >
      {{ plugin.description }}
    </p>
    <p v-if="plugin.claudeOnlyText" class="text-xs text-muted" data-test="plugin-note">
      {{ texts.pluginClaudeOnly }}
    </p>
    <p v-if="plugin.mcpServers" class="text-xs text-muted" data-test="plugin-note">
      {{ texts.pluginMcpSignIn }}
    </p>
    <p v-if="choice?.why" class="text-xs break-words text-fg-2" data-test="plugin-why">
      {{ choice.why }}
    </p>
    <p
      v-for="note in notes"
      :key="note.id"
      class="text-xs break-words text-fg-2"
      data-test="plugin-agent-note"
    >
      {{ note.text }}
    </p>
  </li>
</template>
