<script setup lang="ts">
// A finished transfer's Details (PRD-39 C6): each item that failed or took another name, with
// why, one line each as PRD-38's Details says it. Read from the core when it opens. Closing it
// gives the focus back to the button that opened it (Modal does).
import { ref } from 'vue'
import { errorReason } from '../../files/notice'
import { results, type Transfer, type TransferResult } from '../../files/transfers'
import { baseName } from '../../paths'
import { texts } from '../../texts'
import Modal from '../ui/Modal.vue'

const { transfer } = defineProps<{ transfer: Transfer }>()
const emit = defineEmits<{ close: [] }>()

const status = ref<'loading' | 'ready' | 'error'>('loading')
const lines = ref<string[]>([])

function lineOf(r: TransferResult): string {
  const name = baseName(r.rel)
  if (r.error) {
    const reason = r.error.code === 'CHANGED' ? texts.reasonChanged : errorReason(r.error)
    return `${name} — ${reason}`
  }
  return `${name} — ${texts.savedAs(baseName(r.savedAs ?? ''))}`
}

// Each reading takes a number: one that ends after a later one began is dropped.
let generation = 0

async function load() {
  const mine = ++generation
  status.value = 'loading'
  try {
    const items = await results(transfer.id)
    if (mine !== generation) return
    lines.value = items.map(lineOf)
    status.value = 'ready'
  } catch {
    // Whatever kept it from being read, the same: it can be tried again.
    if (mine === generation) status.value = 'error'
  }
}

void load()

const smallBtn =
  'h-6 shrink-0 rounded-md border border-line px-2 text-[11.5px] font-medium text-fg enabled:hover:bg-sunken'
</script>

<template>
  <Modal :title="texts.transferName(transfer.name, transfer.count)" @close="emit('close')">
    <p
      v-if="status === 'loading'"
      class="text-[13px] text-muted"
      data-test="transfer-details-loading"
    >
      {{ texts.loading }}
    </p>
    <div
      v-else-if="status === 'error'"
      role="alert"
      class="flex flex-wrap items-center gap-1.5 text-[13px] text-error"
      data-test="transfer-details-error"
    >
      <span>{{ texts.transfersUnreadable }}</span>
      <button type="button" :class="smallBtn" data-test="transfer-details-retry" @click="load">
        {{ texts.retry }}
      </button>
    </div>
    <ul v-else class="flex flex-col gap-1 text-[13px]" data-test="transfer-details-list">
      <li v-for="(l, i) in lines" :key="i" class="break-words" data-test="transfer-details-line">
        {{ l }}
      </li>
    </ul>
  </Modal>
</template>
