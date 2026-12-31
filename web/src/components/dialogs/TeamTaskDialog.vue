<script setup lang="ts">
import { computed, nextTick, onMounted, useTemplateRef, watch } from 'vue'
import { waitingButton } from '../../pluginView'
import { titleOf } from '../../sessions'
import { closeTask, moveTo, run, type TeamTask } from '../../teamTasks'
import { countWorkers, sessionAt } from '../../teams'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'
import LeadPicker from './LeadPicker.vue'

const { task } = defineProps<{ task: TeamTask }>()

const title = computed(() => {
  if (task.kind === 'end') return texts.endTeam
  return task.to === null && task.step === 'failed' ? texts.removeFromTeam : texts.moveToTeamTitle
})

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
      <div v-else role="alert" class="flex flex-col gap-1.5 text-[13.5px] break-words">
        <p v-for="(problem, i) in task.problems" :key="i" class="text-error" data-test="team-problem">
          {{ problem }}
        </p>
        <p v-if="task.isPartlyDone" class="text-fg-2" data-test="try-again-text">
          {{ texts.tryAgainForRest }}
        </p>
      </div>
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
        v-else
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
