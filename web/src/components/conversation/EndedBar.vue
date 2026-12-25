<script setup lang="ts">
// The bar under a conversation that does not run, as in V1: that it ended (or why the agent
// exited), the details button, and a round Resume. While it resumes, a line runs along the bar's
// own top edge and the bar says what happens. When Resume can't be pressed the bar says why (but
// not while the history is still being read), and Retry can't be either; when the agent itself is
// the reason, Agent settings is one click away. The view does the resuming.
import { useTemplateRef } from 'vue'
import type { Session } from '../../api'
import { texts } from '../../texts'
import { openAgentSettings } from '../../ui'
import Btn from '../ui/Btn.vue'
import Icon from '../ui/Icon.vue'
import { useMachine } from './machine'
import MoreMenu from './MoreMenu.vue'

const props = defineProps<{
  session: Session
  resumable: boolean
  /** Why Resume can't be pressed, if it can't (and the history is there). */
  notResumable: string | null
  resuming: boolean
  resumeError: string
}>()
// The conversation's machine: its agents are the ones to fix (PRD-33).
const machine = useMachine()
const emit = defineEmits<{ resume: [] }>()
const resumeEl = useTemplateRef<HTMLButtonElement>('resume')
defineExpose({ focus: () => resumeEl.value?.focus() })
</script>

<template>
  <div
    class="relative flex flex-col gap-2 overflow-hidden rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px] text-muted"
    :aria-busy="props.resuming"
    data-test="ended"
  >
    <span
      v-if="props.resuming"
      class="absolute inset-x-0 top-0 h-0.5 w-2/5 animate-indeterminate bg-accent motion-reduce:hidden"
      aria-hidden="true"
      data-test="resume-progress"
    />
    <div class="flex min-h-[30px] items-center justify-between gap-3">
      <span v-if="props.resuming" class="flex min-w-0 items-center gap-2.5 text-fg-2" role="status">
        <span class="mark mark-working" aria-hidden="true" />
        <span class="truncate" data-test="resuming">{{
          texts.resumingConversation(props.session.agentName)
        }}</span>
      </span>
      <span
        v-else-if="props.session.exitReason !== null"
        class="min-w-0 break-words"
        data-test="exited"
        >{{ texts.exited(props.session.agentName, props.session.exitReason) }}</span
      >
      <span v-else class="min-w-0" data-test="ended-text">{{ texts.conversationEnded }}</span>
      <span class="flex shrink-0 items-center gap-1.5">
        <MoreMenu :session="props.session" :can-end="false" />
        <button
          ref="resume"
          type="button"
          class="inline-grid size-8 shrink-0 place-items-center rounded-full bg-fg text-bg transition-colors duration-100 enabled:hover:opacity-85 disabled:opacity-40"
          :disabled="props.resuming || !props.resumable"
          :aria-label="texts.resumeConversation"
          :data-tip="texts.resumeConversation"
          data-test="resume"
          @click="emit('resume')"
        >
          <Icon name="play" :size="14" />
        </button>
      </span>
    </div>
    <p
      v-if="props.notResumable"
      class="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-[13px]"
    >
      <span class="min-w-0 break-words" data-test="not-resumable">{{ props.notResumable }}</span>
      <Btn
        v-if="props.session.agentStatus !== 'ok'"
        size="sm"
        data-test="open-agent-settings"
        @click="openAgentSettings(machine)"
      >
        {{ texts.agentSettings }}
      </Btn>
    </p>
    <p
      v-if="props.resumeError"
      class="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-[13px]"
      data-test="resume-error"
    >
      <span class="min-w-0 break-words text-error" role="alert">{{ props.resumeError }}</span>
      <Btn
        size="sm"
        :disabled="!props.resumable"
        data-test="resume-retry"
        @click="emit('resume')"
        >{{ texts.retry }}</Btn
      >
    </p>
  </div>
</template>
