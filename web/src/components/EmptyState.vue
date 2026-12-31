<script setup lang="ts">
import { computed } from 'vue'
import { sessionsState } from '../sessions'
import { terminalsOf } from '../terminals'
import { texts } from '../texts'
import { openAgentSettings, openNewConversation } from '../ui'
import Btn from './ui/Btn.vue'
import Icon from './ui/Icon.vue'

const kind = computed(() => {
  if (sessionsState.hasAgents === false) return 'noAgents'
  if (sessionsState.sessions === null || sessionsState.hasAgents === null) return 'loading'
  const terminals = terminalsOf('local').terminals ?? []
  return sessionsState.sessions.length + terminals.length === 0 ? 'noConversations' : 'pick'
})

const shown = computed(() => {
  switch (kind.value) {
    case 'noAgents':
      return { title: texts.emptyNoAgentsTitle, hint: texts.emptyNoAgentsHint }
    case 'noConversations':
      return { title: texts.emptyNoConversationsTitle, hint: texts.emptyNoConversationsHint }
    default:
      return { title: texts.emptyPickTitle, hint: texts.emptyPickHint }
  }
})
</script>

<template>
  <p v-if="kind === 'loading'" class="p-6 text-[13.5px] text-muted" data-test="content-loading">
    {{ texts.loading }}
  </p>
  <div
    v-else
    class="flex min-h-full flex-col items-center justify-center p-6 text-center"
    :data-empty="kind"
    data-test="empty"
  >
    <h1 class="mb-1.5 text-base font-semibold" data-test="empty-title">{{ shown.title }}</h1>
    <p class="mb-4 text-[13.5px] text-muted" data-test="empty-hint">{{ shown.hint }}</p>
    <Btn
      v-if="kind === 'noAgents'"
      variant="primary"
      data-test="empty-action"
      @click="openAgentSettings()"
    >
      <Icon name="settings" />
      {{ texts.agentSettings }}
    </Btn>
    <Btn v-else variant="primary" data-test="empty-action" @click="openNewConversation()">
      <Icon name="plus" />
      {{ texts.newConversation }}
    </Btn>
  </div>
</template>
