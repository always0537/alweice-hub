<script setup lang="ts">
// The question asked before items are deleted permanently: chosen so, or because they can't go to
// the trash on their disk (PRD-38 decision 18). Closing it deletes nothing.
import { onBeforeUnmount } from 'vue'
import { answerForeverAsk, foreverAsk } from '../../files/deleteItems'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'

// The panel gone with the question open (closed): nothing is deleted forever.
onBeforeUnmount(() => answerForeverAsk(false))
</script>

<template>
  <Modal
    v-if="foreverAsk.title !== null"
    :title="foreverAsk.title"
    data-test="forever-confirm"
    @close="answerForeverAsk(false)"
  >
    <ul v-if="foreverAsk.names.length > 0" class="scroll-thin max-h-48 overflow-y-auto text-[13px]">
      <li v-for="(name, i) in foreverAsk.names" :key="i" class="truncate">{{ name }}</li>
    </ul>
    <template #footer>
      <Btn data-test="forever-cancel" @click="answerForeverAsk(false)">{{ texts.cancel }}</Btn>
      <Btn variant="primary" data-test="forever-delete" @click="answerForeverAsk(true)">
        {{ texts.deleteForever }}
      </Btn>
    </template>
  </Modal>
</template>
