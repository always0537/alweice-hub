<script setup lang="ts">
// The question asked when items can't go to the trash on their disk (PRD-38 decision 18): delete
// them forever, or not. Closing it is not.
import { onBeforeUnmount } from 'vue'
import { answerForeverAsk, foreverAsk } from '../../files/deleteItems'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'

// The tree gone with the question open (the panel closed): nothing is deleted forever.
onBeforeUnmount(() => answerForeverAsk(false))
</script>

<template>
  <Modal
    v-if="foreverAsk.names"
    :title="texts.noTrashAsk"
    data-test="forever-confirm"
    @close="answerForeverAsk(false)"
  >
    <ul class="scroll-thin max-h-48 overflow-y-auto text-[13px]">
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
