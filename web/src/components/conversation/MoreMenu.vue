<script setup lang="ts">
import { useId, useTemplateRef } from 'vue'
import type { Session, SessionPlace } from '../../api'
import { askWhereToMove, endTeamOf, leaveTeam } from '../../teamTasks'
import { hasTeams, hasWorkers } from '../../teams'
import { texts } from '../../texts'
import { useAnchoredPopover } from '../ui/anchoredPopover'
import Btn from '../ui/Btn.vue'
import CopyBtn from '../ui/CopyBtn.vue'
import Icon from '../ui/Icon.vue'
import { useMachine } from './machine'

const props = defineProps<{
  session: Session
  canEnd: boolean
  ending?: boolean
  endError?: string
}>()
const emit = defineEmits<{ end: [] }>()

const panelId = `more-${useId()}`
const buttonEl = useTemplateRef<HTMLButtonElement>('button')
const panelEl = useTemplateRef<HTMLDivElement>('panel')

function placeFor(r: DOMRect): Record<string, string> {
  const width = Math.min(360, window.innerWidth - 16)
  const left = Math.max(8, Math.min(r.left, window.innerWidth - 8 - width))
  const above = r.top - 8
  const below = window.innerHeight - r.bottom - 8
  return {
    left: `${left}px`,
    width: `${width}px`,
    ...(above >= below
      ? { bottom: `${window.innerHeight - r.top + 4}px`, maxHeight: `${above}px` }
      : { top: `${r.bottom + 4}px`, maxHeight: `${below}px` }),
  }
}

const { open, place, show, hide, onEscape, onFocusOut } = useAnchoredPopover(
  buttonEl,
  panelEl,
  placeFor,
)
const onKey = (e: KeyboardEvent) => void onEscape(e)

const machine = useMachine()

function closeThen(act: (at: SessionPlace) => void) {
  hide(true)
  act({ machine: machine.value, id: props.session.id })
}
</script>

<template>
  <button
    ref="button"
    type="button"
    class="inline-grid size-7 shrink-0 place-items-center rounded-md text-muted transition-colors duration-100 hover:bg-surface-hover hover:text-fg"
    :class="open ? 'bg-surface-hover text-fg' : ''"
    :aria-label="texts.conversationDetails"
    :data-tip="texts.conversationDetails"
    aria-haspopup="dialog"
    :aria-expanded="open"
    :aria-controls="panelId"
    data-test="more"
    @click="open ? hide(true) : show()"
    @keydown="onKey"
  >
    <Icon name="more" />
  </button>
  <div
    :id="panelId"
    ref="panel"
    popover="manual"
    role="dialog"
    tabindex="-1"
    :aria-label="texts.conversationDetails"
    class="scroll-thin fixed inset-auto m-0 hidden flex-col gap-2.5 open:flex overflow-y-auto rounded-lg border border-line bg-surface p-3 text-[13px] text-fg shadow-md outline-none"
    :style="place"
    data-test="more-menu"
    @keydown="onKey"
    @focusout="onFocusOut"
  >
    <p class="font-medium break-words" data-test="session-agent">{{ props.session.agentName }}</p>
    <div class="flex min-w-0 flex-col gap-0.5">
      <span class="flex items-center justify-between gap-2 text-[12px] text-muted">
        {{ texts.sessionId }}
        <CopyBtn :text="props.session.agentSessionId" :label="texts.copy" data-test="copy-id" />
      </span>
      <code class="font-mono text-[12px] break-all text-fg-2" data-test="session-id">{{
        props.session.agentSessionId
      }}</code>
    </div>
    <p class="font-mono text-[12px] break-all text-fg-2" data-test="session-cwd">
      {{ props.session.cwd }}
    </p>
    <div v-if="hasTeams()" class="flex flex-wrap gap-1.5 border-t border-line pt-2.5">
      <Btn size="sm" data-test="move-to-team" @click="closeThen(askWhereToMove)">
        {{ texts.moveToTeam }}
      </Btn>
      <Btn
        v-if="props.session.lead"
        size="sm"
        data-test="remove-from-team"
        @click="closeThen(leaveTeam)"
      >
        {{ texts.removeFromTeam }}
      </Btn>
      <Btn
        v-else-if="hasWorkers(props.session)"
        size="sm"
        data-test="end-team"
        @click="closeThen(endTeamOf)"
      >
        {{ texts.endTeam }}
      </Btn>
    </div>
    <div v-if="props.canEnd" class="flex flex-col items-start gap-1.5 border-t border-line pt-2.5">
      <Btn size="sm" :disabled="props.ending" data-test="end-session" @click="emit('end')">
        {{ texts.end }}
      </Btn>
      <p v-if="props.endError" class="text-error" role="alert" data-test="end-error">
        {{ props.endError }}
      </p>
    </div>
  </div>
</template>
