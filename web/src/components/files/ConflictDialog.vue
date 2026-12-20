<script setup lang="ts">
// The name conflict asked now (conflicts.ts), one at a time: the question is the title.
import { computed } from 'vue'
import {
  answerConflict,
  closeConflicts,
  conflictState,
  currentQuestion,
  questionsLeft,
} from '../../files/conflicts'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'

const question = computed(() => currentQuestion())
</script>

<template>
  <Modal
    v-if="question"
    :title="texts.conflictExists(question.name)"
    data-test="conflict-dialog"
    @close="closeConflicts"
  >
    <label v-if="questionsLeft() > 0" class="flex items-center gap-2 text-[13px]">
      <input v-model="conflictState.applyAll" type="checkbox" data-test="conflict-apply-all" />
      {{ texts.applyToRemaining }}
    </label>
    <template #footer>
      <Btn variant="primary" data-test="conflict-replace" @click="answerConflict('replace')">
        {{ texts.replace }}
      </Btn>
      <Btn data-test="conflict-keep" @click="answerConflict('keep')">{{ texts.keepBoth }}</Btn>
      <Btn data-test="conflict-skip" @click="answerConflict('skip')">{{ texts.skip }}</Btn>
    </template>
  </Modal>
</template>
