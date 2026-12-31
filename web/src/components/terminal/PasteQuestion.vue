<script setup lang="ts">
import { nextTick, onMounted, useTemplateRef } from 'vue'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'

defineProps<{ lines: number }>()
const emit = defineEmits<{ answer: [isYes: boolean] }>()

const cancel = useTemplateRef<InstanceType<typeof Btn>>('cancel')
onMounted(async () => {
  // Once the dialog is open: that gives the focus to its first button.
  await nextTick()
  ;(cancel.value?.$el as HTMLElement | undefined)?.focus()
})
</script>

<template>
  <Modal :title="texts.pasteLines(lines)" data-test="paste-question" @close="emit('answer', false)">
    <p class="text-[13.5px] text-muted">{{ texts.pasteLinesRun }}</p>
    <template #footer>
      <Btn variant="primary" data-test="paste-yes" @click="emit('answer', true)">{{ texts.paste }}</Btn>
      <Btn ref="cancel" data-test="paste-cancel" @click="emit('answer', false)">{{ texts.cancel }}</Btn>
    </template>
  </Modal>
</template>
