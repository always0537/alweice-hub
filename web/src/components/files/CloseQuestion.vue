<script setup lang="ts">
// Asked before a file's tab is closed whose words cannot be saved (PRD-40 decision 20): they go
// with it, or it stays.
import { nextTick, onBeforeUnmount, useTemplateRef, watch } from 'vue'
import { closeQuestion, dropGoneQuestions, setAsking } from '../../files/edit/tabEdits'
import { texts } from '../../texts'
import { tabs } from '../../workspace/tabs'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'

setAsking(true)
onBeforeUnmount(() => setAsking(false))
watch(tabs, dropGoneQuestions)

const cancel = useTemplateRef<InstanceType<typeof Btn>>('cancel')
watch(closeQuestion, async (question) => {
  if (question === null) return
  // Once the dialog is open: that gives the focus to its first button.
  await nextTick()
  ;(cancel.value?.$el as HTMLElement | undefined)?.focus()
})
</script>

<template>
  <Modal
    v-if="closeQuestion"
    :key="closeQuestion.key"
    :title="texts.editCloseAnyway(closeQuestion.name)"
    data-test="close-question"
    @close="closeQuestion.answer(false)"
  >
    <template #footer>
      <Btn data-test="close-discard" @click="closeQuestion.answer(true)">
        {{ texts.editDiscard }}
      </Btn>
      <Btn ref="cancel" data-test="close-cancel" @click="closeQuestion.answer(false)">
        {{ texts.cancel }}
      </Btn>
    </template>
  </Modal>
</template>
