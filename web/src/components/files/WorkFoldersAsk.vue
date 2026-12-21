<script setup lang="ts">
// The question asked before changing a folder a chat works in (PRD-38 decision 20): the chats,
// the ones working now marked, and Cancel or Continue. Closing it is Cancel.
import { onBeforeUnmount } from 'vue'
import { answerWorkFolders, workFoldersAsk } from '../../files/workFolders'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'

// The panel gone with the question open (closed): nothing is changed.
onBeforeUnmount(() => answerWorkFolders(false))
</script>

<template>
  <Modal
    v-if="workFoldersAsk.chats"
    :title="texts.workFoldersAsk(workFoldersAsk.chats.length)"
    data-test="work-folders-ask"
    @close="answerWorkFolders(false)"
  >
    <ul class="scroll-thin max-h-48 overflow-y-auto text-[13px]">
      <li
        v-for="(chat, i) in workFoldersAsk.chats"
        :key="i"
        class="truncate"
        data-test="work-folders-chat"
      >
        {{ chat.title }}{{ chat.working ? texts.workingNow : '' }}
      </li>
    </ul>
    <template #footer>
      <Btn data-test="work-folders-cancel" @click="answerWorkFolders(false)">{{ texts.cancel }}</Btn>
      <Btn variant="primary" data-test="work-folders-continue" @click="answerWorkFolders(true)">
        {{ texts.continue }}
      </Btn>
    </template>
  </Modal>
</template>
