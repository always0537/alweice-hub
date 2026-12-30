<script setup lang="ts">
import { onBeforeUnmount } from 'vue'
import { answerWorkFolders, workFoldersAsk } from '../../files/workFolders'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'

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
