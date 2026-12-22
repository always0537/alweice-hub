<script setup lang="ts">
// The transfers between machines (PRD-39 C6), every machine's, in the files panel in place of the
// tree: the same list on every device, newest first, kept up by the core's events.
import { nextTick, onMounted, useId, useTemplateRef } from 'vue'
import { transfers, transfersStatus } from '../../files/transfers'
import { closeTransfers, focusBeforeTransfers } from '../../files/transfersView'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'

const titleId = `transfers-${useId()}`
const rootEl = useTemplateRef<HTMLElement>('root')
const backEl = useTemplateRef<HTMLButtonElement>('backButton')

const list = transfers()
const status = transfersStatus()

// The first row, or Back to files when there is none.
onMounted(async () => {
  await nextTick()
  const row = rootEl.value?.querySelector<HTMLElement>('[data-test=transfer-row]')
  ;(row ?? backEl.value)?.focus()
})

/** Back to the tree, the focus where it was before (or on the tree's own row). */
async function back() {
  const panel = rootEl.value?.closest('[data-test=file-panel]')
  closeTransfers()
  await nextTick()
  const to =
    focusBeforeTransfers() ??
    panel?.querySelector<HTMLElement>('[data-test=tree] [data-test=tree-item][tabindex="0"]')
  to?.focus()
}

const iconBtn =
  'inline-grid size-8 shrink-0 place-items-center rounded-lg text-muted hover:bg-sunken hover:text-fg'
</script>

<template>
  <section
    ref="root"
    class="flex min-h-0 flex-1 flex-col"
    :aria-labelledby="titleId"
    data-test="transfers"
  >
    <div class="flex shrink-0 items-center gap-1.5 border-b border-line px-2 py-1.5">
      <button
        ref="backButton"
        type="button"
        :class="iconBtn"
        :aria-label="texts.backToFiles"
        :data-tip="texts.backToFiles"
        data-test="transfers-back"
        @click="back"
      >
        <Icon name="chevron" :size="14" class="rotate-180" />
      </button>
      <h2
        :id="titleId"
        class="min-w-0 flex-1 truncate text-[13px] font-semibold"
        data-test="transfers-title"
      >
        {{ texts.transfersTitle }}
      </h2>
    </div>
    <p
      v-if="status === 'loading'"
      class="p-3 text-[13px] text-muted"
      data-test="transfers-loading"
    >
      {{ texts.loading }}
    </p>
    <div v-else role="list" :aria-labelledby="titleId" class="min-h-0 flex-1 overflow-y-auto">
      <div
        v-for="t in list"
        :key="t.id"
        role="listitem"
        tabindex="-1"
        class="border-b border-line px-3 py-2 text-[13px] outline-none focus-visible:bg-sunken"
        :data-id="t.id"
        data-test="transfer-row"
      >
        {{ t.name }}
      </div>
    </div>
  </section>
</template>
