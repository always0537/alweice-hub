<script setup lang="ts">
import { onMounted, useTemplateRef } from 'vue';
import { useI18n } from 'vue-i18n';
import Icon from './Icon.vue';

const { title, wide = false } = defineProps<{ title: string; wide?: boolean }>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
defineSlots<{ default(): unknown; footer?(): unknown }>();

const dialogEl = useTemplateRef<HTMLDialogElement>('dialog');
onMounted(() => dialogEl.value?.showModal());

function onBackdrop(e: MouseEvent) {
  if (e.target === dialogEl.value) emit('close');
}
</script>

<template>
  <dialog
    ref="dialog"
    class="m-auto max-h-[min(720px,90dvh)] w-[min(var(--w),calc(100vw-24px))] flex-col overflow-hidden rounded-xl open:flex border border-line bg-surface p-0 text-fg shadow-drawer backdrop:bg-scrim"
    :style="{ '--w': wide ? '760px' : '480px' }"
    :aria-label="title"
    @cancel.prevent="emit('close')"
    @click="onBackdrop"
  >
    <header class="flex items-center gap-2 border-b border-line py-3 pr-3 pl-5">
      <h2 class="flex-1 text-[15px] font-semibold">{{ title }}</h2>
      <button
        type="button"
        class="inline-grid size-[30px] place-items-center rounded-lg text-muted hover:bg-sunken hover:text-fg"
        :aria-label="t('common.close')"
        @click="emit('close')"
      >
        <Icon name="close" />
      </button>
    </header>
    <div class="scroll-thin min-h-0 flex-1 overflow-y-auto px-5 py-4">
      <slot />
    </div>
    <footer v-if="$slots.footer" class="flex items-center justify-end gap-2 border-t border-line px-5 py-3">
      <slot name="footer" />
    </footer>
  </dialog>
</template>
