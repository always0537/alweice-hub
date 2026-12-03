<script setup lang="ts">
import { ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import type { Question } from '../types';

// Multiple answers are joined with ", " as Claude Code's AskUserQuestion expects
const { q } = defineProps<{ q: Question }>();
const { t } = useI18n();
const answer = defineModel<string | null>({ default: null });

const OTHER = '__other';
const picked = ref<string[]>([]);
const otherText = ref('');

const isPicked = (key: string) => picked.value.includes(key);

function toggle(key: string) {
  if (!q.multiSelect) picked.value = [key];
  else picked.value = isPicked(key) ? picked.value.filter((k) => k !== key) : [...picked.value, key];
}

function pickOther() {
  if (!q.multiSelect) picked.value = [OTHER];
  else if (!isPicked(OTHER)) picked.value = [...picked.value, OTHER];
}

watch(
  [picked, otherText],
  () => {
    const parts = picked.value.map((k) => (k === OTHER ? otherText.value.trim() : k)).filter(Boolean);
    answer.value = parts.length > 0 ? parts.join(', ') : null;
  },
  { deep: true },
);

const option = (key: string) => [
  'grid cursor-pointer grid-cols-[auto_1fr] gap-x-2.5 rounded-lg border bg-surface px-3 py-2 transition-colors duration-100 hover:bg-surface-hover',
  isPicked(key) ? 'border-waiting shadow-[0_0_0_1px_var(--waiting)]' : 'border-line',
];
const input = 'row-span-2 mt-1 accent-waiting';
</script>

<template>
  <fieldset class="m-0 min-w-0 border-0 p-0">
    <legend class="mb-2.5 text-[14.5px] font-semibold text-fg">{{ q.question }}</legend>
    <div class="grid gap-1.5">
      <label v-for="o in q.options" :key="o.label" :class="option(o.label)">
        <input :type="q.multiSelect ? 'checkbox' : 'radio'" :name="q.question" :checked="isPicked(o.label)" :class="input" @change="toggle(o.label)" />
        <span class="font-medium text-fg">{{ o.label }}</span>
        <span class="text-[13px] text-muted">{{ o.description }}</span>
      </label>
      <label :class="option(OTHER)">
        <input :type="q.multiSelect ? 'checkbox' : 'radio'" :name="q.question" :checked="isPicked(OTHER)" :class="input" @change="toggle(OTHER)" />
        <span class="font-medium text-fg">{{ t('question.other') }}</span>
        <input
          v-model="otherText"
          type="text"
          :placeholder="t('question.otherPlaceholder')"
          class="col-start-2 mt-1.5 rounded-sm border border-line bg-sunken px-2 py-[5px] text-fg focus:border-waiting focus:outline-none"
          @focus="pickOther"
          @input="otherText && pickOther()"
        />
      </label>
    </div>
  </fieldset>
</template>
