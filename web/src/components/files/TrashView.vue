<script setup lang="ts">
// Recently deleted (PRD-38 C8): machine `machine`'s trash, in the files panel in place of the
// tree. Nothing in it can be pressed while the machine's files cannot be changed (offline, or a
// Hub too old to manage them).
import { computed, nextTick, onMounted, useId, useTemplateRef } from 'vue'
import type { MachineId } from '../../api'
import { filesManage } from '../../files/manage'
import { closeTrash, focusBefore } from '../../files/trashView'
import { machineOf } from '../../machines'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'

const { machine } = defineProps<{ machine: MachineId }>()

const titleId = `trash-${useId()}`
const titleEl = useTemplateRef<HTMLHeadingElement>('title')
onMounted(() => titleEl.value?.focus())

const view = computed(() => (machine === 'local' ? null : machineOf(machine)))
const name = computed(() => view.value?.name ?? machine)
const manage = computed(() => filesManage(machine))
/** Why nothing can be pressed; `null` when it can. */
const blocked = computed(() => {
  if (manage.value === 'ok') return null
  return manage.value === 'offline'
    ? texts.filesOffline(name.value)
    : texts.filesManageOutdated(name.value, view.value?.remoteVersion ?? texts.versionUnknown)
})

/** Back to the tree, the focus where it was before (or on the tree's own row). */
async function back() {
  const panel = titleEl.value?.closest('[data-test=file-panel]')
  closeTrash()
  await nextTick()
  const to =
    focusBefore() ??
    panel?.querySelector<HTMLElement>('[data-test=tree] [data-test=tree-item][tabindex="0"]')
  to?.focus()
}

const iconBtn =
  'inline-grid size-8 shrink-0 place-items-center rounded-lg text-muted hover:bg-sunken hover:text-fg'
</script>

<template>
  <section class="flex min-h-0 flex-1 flex-col" :aria-labelledby="titleId" data-test="trash">
    <div class="flex shrink-0 items-center gap-1.5 border-b border-line px-2 py-1.5">
      <button
        type="button"
        :class="iconBtn"
        :aria-label="texts.backToFiles"
        :data-tip="texts.backToFiles"
        data-test="trash-back"
        @click="back"
      >
        <Icon name="chevron" :size="14" class="rotate-180" />
      </button>
      <h2
        :id="titleId"
        ref="title"
        tabindex="-1"
        class="min-w-0 flex-1 truncate text-[13px] font-semibold outline-none"
        data-test="trash-title"
      >
        {{ texts.recentlyDeleted }}
      </h2>
    </div>
    <p
      v-if="blocked"
      role="status"
      class="shrink-0 border-b border-line px-3 py-2 text-[12.5px] text-muted"
      data-test="trash-blocked"
    >
      {{ blocked }}
    </p>
  </section>
</template>
