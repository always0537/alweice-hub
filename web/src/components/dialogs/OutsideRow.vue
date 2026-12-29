<script setup lang="ts">
// A plugin an agent has that is not the Hub's: whether it is on, which the Hub does not change, and
// Move to Hub, which asks first, or why it cannot be moved. It can be there only for the project the page
// is about.
import { computed, nextTick, ref, useTemplateRef, watch } from 'vue'
import { useKeptFocus } from '../../keptFocus'
import { failureText, type FailureText } from '../../pluginFailures'
import {
  agentNameOf,
  isChange,
  isSameName,
  isUnfinished,
  jobText,
  pluginKey,
  type PluginsContext,
  waitingButton,
  whyNotMoved,
} from '../../pluginView'
import type { FoundPlugin, PluginJob } from '../../plugins'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import InfoTip from '../ui/InfoTip.vue'
import MoveConfirm from './MoveConfirm.vue'
import PluginFailure from './PluginFailure.vue'

const { found, agent, context } = defineProps<{
  found: FoundPlugin
  /** The id of the agent that has it. */
  agent: string
  context: PluginsContext
}>()

const rowEl = useTemplateRef<HTMLElement>('row')
useKeptFocus(rowEl)

/** The key of the project that has it; `null`: the agent has it for all of them. */
const project = computed(() => (found.project ? context.followed.state.project : null))
const agentName = computed(() => agentNameOf(agent, context))
const facts = computed(() =>
  [
    found.marketplace ?? texts.unknownMarketplace,
    found.enabled ? texts.pluginOn : texts.pluginOff,
    ...(project.value === null ? [] : [texts.onlyThisProject]),
  ].join(' · '),
)
const why = computed(() => whyNotMoved(found, agentName.value))

const isAbout = (job: PluginJob) =>
  job.plugin !== null &&
  isSameName(job.plugin, found.name) &&
  (found.move === null || job.marketplace === found.move.marketplace)
/** Moves it in this agent, or was asked for elsewhere, which leaves open in which. */
const isHere = (job: PluginJob) =>
  job.kind === 'move' &&
  isAbout(job) &&
  (job.project ?? null) === project.value &&
  (context.moves.agentOf(job.id) ?? agent) === agent

const job = computed(() => context.followed.state.jobs.filter(isHere).at(-1))
/** What goes on with it here; `null` when nothing does. */
const doing = computed(() => {
  if (job.value && isUnfinished(job.value)) return jobText(job.value)
  const { move } = found
  if (move !== null && context.moves.isAsking(move, agent, project.value)) return texts.pluginJob.waiting
  // It worked, and the agent did not say yet what it has now.
  const moved = context.followed.state.outside.get(agent)?.moved ?? []
  return moved.some(isHere) ? texts.pluginJob.moving : null
})
/** The Hub's plugin of the same name is being changed, too. */
const busy = computed(() => {
  if (doing.value !== null) return true
  const { move } = found
  if (move !== null && context.updates.asking.has(pluginKey(move.marketplace, move.plugin))) {
    return true
  }
  const { jobs } = context.followed.state
  return jobs.some((job) => isChange(job.kind) && isUnfinished(job) && isAbout(job))
})

const isAsking = ref(false)
watch(
  () => found.move === null,
  () => (isAsking.value = false),
)
const buttonEl = useTemplateRef<InstanceType<typeof Btn>>('button')

function toggle() {
  if (!busy.value) isAsking.value = !isAsking.value
}
async function answer(isYes: boolean) {
  isAsking.value = false
  if (isYes) move()
  await nextTick()
  buttonEl.value?.$el.focus()
}
function move() {
  if (found.move === null || busy.value) return
  void context.moves.ask(found.move, agent, project.value)
}

const failure = computed<(FailureText & { retry?: () => void }) | null>(() => {
  const again = found.move === null ? undefined : move
  // A refused request is later than the job that failed.
  const refused = found.move && context.moves.refusedOf(found.move, agent, project.value)
  if (refused) return { ...refused, retry: again }
  if (!job.value?.error || doing.value !== null) return null
  const { id, error, failures } = job.value
  // The row says why by itself.
  if (error.code === 'CANT_INSTALL' || error.code === 'NO_AGENTS') return null
  if (error.code === 'SAME_NAME' && found.blocked === 'same_name') return null
  if (failures.length > 0) {
    const message = failures.find((failed) => failed.agent === agent)?.message
    if (message === undefined) return null
    return { text: texts.couldntMovePlugin(agentName.value, message), detail: null, retry: again }
  }
  const said = failureText(error, context.machineName, found.name)
  // Asked for elsewhere: nobody has agreed here. In a project the same is asked for again at once: the
  // Hub's is not turned on for any agent outside of it.
  const isAgreed = context.moves.agentOf(id) !== undefined || project.value !== null
  return { ...said, retry: isAgreed || !again ? again : () => (isAsking.value = true) }
})
</script>

<template>
  <li
    ref="row"
    tabindex="-1"
    class="flex flex-col gap-2 py-2.5 outline-none"
    :aria-label="found.name"
    data-test="outside-plugin"
    :data-name="found.name"
  >
    <div class="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3">
      <div class="min-w-0">
        <div class="flex items-center gap-1">
          <p class="min-w-0 text-[14px] font-semibold break-words" data-test="plugin-name">
            {{ found.name }}
          </p>
          <InfoTip v-if="why" :label="texts.aboutPlugin(found.name)">
            <p class="break-words" data-test="plugin-why">{{ why }}</p>
          </InfoTip>
        </div>
        <p class="text-xs break-words text-muted" data-test="plugin-facts">{{ facts }}</p>
      </div>
      <Btn
        v-if="found.move"
        ref="button"
        size="sm"
        :class="waitingButton"
        :aria-disabled="busy || undefined"
        :aria-expanded="isAsking"
        data-test="plugin-move"
        @click="toggle"
      >
        {{ doing ?? texts.moveToHub }}
      </Btn>
      <span v-else class="text-[13px] text-muted" data-test="plugin-cant-move">
        {{ doing ?? texts.cantMove }}
      </span>
    </div>
    <MoveConfirm
      v-if="found.move && isAsking"
      :found="found"
      :move="found.move"
      :agent="agent"
      :context="context"
      :busy="busy"
      @cancel="answer(false)"
      @move="answer(true)"
    />
    <PluginFailure
      v-if="failure"
      :text="failure.text"
      :detail="failure.detail"
      :busy="busy"
      :retry="failure.retry"
    />
  </li>
</template>
