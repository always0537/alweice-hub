<script setup lang="ts">
// What the conversation area shows when no conversation is picked (or the address names one
// that is not on Hub's list): what to do next, depending on whether there are agents and
// conversations yet.
import { computed } from 'vue'
import { sessionsState } from '../sessions'
import { texts } from '../texts'
import { openAgentSettings, openNewConversation } from '../ui'
import Btn from './ui/Btn.vue'
import Icon from './ui/Icon.vue'

const kind = computed(() => {
  if (sessionsState.hasAgents === false) return 'noAgents'
  if (sessionsState.sessions === null || sessionsState.hasAgents === null) return 'loading'
  return sessionsState.sessions.length === 0 ? 'noConversations' : 'pick'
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
