<script setup lang="ts">
import { computed, nextTick, onMounted, useTemplateRef, watch } from 'vue'
import { waitingButton } from '../../pluginView'
import { titleOf } from '../../sessions'
import { closeTask, moveTo, run, type TeamTask } from '../../teamTasks'
import { countWorkers, sessionAt } from '../../teams'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'
import TeamFailures from '../ui/TeamFailures.vue'
import LeadPicker from './LeadPicker.vue'

const { task } = defineProps<{ task: TeamTask }>()

const title = computed(() => {
  if (task.kind === 'end') return texts.endTeam
  if (task.kind === 'takeOver') return texts.takeOver
  return task.to === null && task.step === 'failed' ? texts.removeFromTeam : texts.moveToTeamTitle
})

const SAY = {
  move: texts.couldntMove,
  end: texts.couldntEnd,
  takeOver: texts.couldntTakeOverOne,
}

const question = computed(() => {
  const moved = sessionAt(task.session)
  const lead = task.to && sessionAt(task.to)
  const [name, to] = [moved, lead].map((s) => (s ? titleOf(s) : texts.untitledConversation))
  return texts.moveTeamConfirm(name!, moved ? countWorkers(moved).count : 0, to!)
})

const cancelButton = useTemplateRef<InstanceType<typeof Btn>>('cancel')
const againButton = useTemplateRef<InstanceType<typeof Btn>>('again')

async function focusStep() {
  await nextTick()
  const button = againButton.value ?? cancelButton.value
  ;(button?.$el as HTMLElement | undefined)?.focus()
}
onMounted(focusStep)
watch(() => task.step, focusStep)

const send = () => void run(task)
</script>

<template>
  <Modal :title="title" @close="closeTask(task)">
    <div data-test="team-task" :data-step="task.step">
      <LeadPicker
        v-if="task.step === 'choose'"
        :moved="task.session"
        :busy="task.isGoing"
        @pick="(lead) => moveTo(task, lead)"
      />
      <p
        v-else-if="task.step === 'confirm'"
        class="text-[13.5px] break-words"
        data-test="move-team-text"
      >
        {{ question }}
      </p>
      <p
        v-else-if="task.refusal"
        class="text-[13.5px] break-words whitespace-pre-line text-error"
        role="alert"
        data-test="team-refusal"
      >
        {{ task.refusal }}
      </p>
      <TeamFailures v-else :failed="task.failed" :say="SAY[task.kind]" />
    </div>
    <template v-if="task.step !== 'choose'" #footer>
      <Btn ref="cancel" data-test="team-cancel" @click="closeTask(task)">{{ texts.cancel }}</Btn>
      <Btn
        v-if="task.step === 'confirm'"
        variant="primary"
        :class="waitingButton"
        :aria-disabled="task.isGoing || undefined"
        data-test="confirm-move-team"
        @click="send"
      >
        {{ texts.move }}
      </Btn>
      <Btn
        v-else-if="task.canTryAgain"
        ref="again"
        variant="primary"
        :class="waitingButton"
        :aria-disabled="task.isGoing || undefined"
        data-test="team-again"
        @click="send"
      >
        {{ texts.tryAgain }}
      </Btn>
    </template>
  </Modal>
</template>
