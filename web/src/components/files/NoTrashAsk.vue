<script setup lang="ts">
// The question asked before pasting what was cut on a machine that has no trash for it (PRD-39
// decision 14): the items, then whether the originals are deleted forever or kept once copied.
// Closing it pastes nothing.
import { onBeforeUnmount } from 'vue'
import { answerNoTrash, closeNoTrash, noTrashAsk } from '../../files/transferAsk'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'

onBeforeUnmount(closeNoTrash)
</script>

<template>
  <Modal
    v-if="noTrashAsk.machine !== null"
    :title="texts.noTrashTitle(noTrashAsk.machine)"
    data-test="no-trash-ask"
    @close="answerNoTrash(null)"
  >
    <ul class="scroll-thin max-h-48 overflow-y-auto text-[13px]">
      <li
        v-for="(name, i) in noTrashAsk.names"
        :key="i"
        class="truncate"
        data-test="no-trash-item"
      >
        {{ name }}
      </li>
    </ul>
    <p class="mt-2 text-[13px]" data-test="no-trash-after">{{ texts.afterCopying }}</p>
    <template #footer>
      <Btn data-test="no-trash-delete" @click="answerNoTrash('delete')">
        {{ texts.deleteOriginalsForever }}
      </Btn>
      <Btn variant="primary" data-test="no-trash-keep" @click="answerNoTrash('keep')">
        {{ texts.keepOriginals }}
      </Btn>
    </template>
  </Modal>
</template>
