<script setup lang="ts">
import hljs from 'highlight.js/lib/common';
import { computed, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { api } from '../api';
import { formatSize, isMarkdown, languageOf } from '../files';
import type { FileView } from '../types';
import { useCopy } from '../useCopy';
import Icon from './Icon.vue';
import ImageView from './ImageView.vue';
import Markdown from './Markdown.vue';

// Highlighting a very large file freezes the page for seconds
const HIGHLIGHT_MAX = 300 * 1024;

// machine: shown before the path when there is more than one machine
const props = defineProps<{ machineId: string; machine?: string; path: string; refreshTick: number }>();
const emit = defineEmits<{ openFile: [path: string] }>();
const { t } = useI18n();
const { copied, copy } = useCopy();

const view = ref<FileView>();
const error = ref('');
const loading = ref(false);
const markdownMode = ref<'preview' | 'source'>('preview');

async function load() {
  loading.value = true;
  try {
    view.value = await api.file(props.machineId, props.path);
    error.value = '';
  } catch (e) {
    error.value = (e as Error).message;
  } finally {
    loading.value = false;
  }
}
watch(() => props.machineId + props.path, () => ((view.value = undefined), load()), { immediate: true });
watch(() => props.refreshTick, load);

const folder = computed(() => props.path.slice(0, Math.max(props.path.lastIndexOf('/'), props.path.lastIndexOf('\\')) + 1));
const name = computed(() => props.path.slice(folder.value.length));
const markdown = computed(() => isMarkdown(props.path) && view.value?.kind === 'text');
const showSource = computed(() => view.value?.kind === 'text' && (!markdown.value || markdownMode.value === 'source'));

const text = computed(() => (view.value?.kind === 'text' ? view.value.text : ''));
const lineNumbers = computed(() => {
  const lines = text.value.replace(/\n$/, '').split('\n').length;
  return Array.from({ length: lines }, (_, i) => i + 1).join('\n');
});
const highlighted = computed(() => {
  if (!showSource.value) return '';
  const lang = languageOf(props.path);
  // hljs escapes its output; plain text is escaped here
  return lang && text.value.length <= HIGHLIGHT_MAX
    ? hljs.highlight(text.value, { language: lang }).value
    : text.value.replace(/[&<>]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' })[c]!);
});

const shownBytes = computed(() => new TextEncoder().encode(text.value).length);

const markdownFile = computed(() => ({ path: props.path, imageUrl: (p: string) => api.rawUrl(props.machineId, p) }));
const imageUrl = computed(() => (view.value?.kind === 'image' ? api.rawUrl(props.machineId, props.path, view.value.mtime) : ''));

const iconBtn = 'inline-grid size-7 place-items-center rounded-md text-muted transition-colors duration-100 hover:bg-sunken hover:text-fg';
const segment = 'h-6 rounded-[5px] px-2 text-[12px] font-medium transition-colors duration-100';
</script>

<template>
  <section class="flex min-h-0 min-w-0 flex-1 flex-col bg-bg" :aria-label="path">
    <header class="flex h-10 shrink-0 items-center gap-2 border-b border-line pr-1.5 pl-4 max-md:pl-3">
      <button
        type="button"
        class="flex min-w-0 items-baseline font-mono text-[12.5px] whitespace-nowrap"
        :aria-label="t('files.copyPath')"
        :data-tip="copied ? t('files.pathCopied') : t('files.copyPath')"
        @click="copy(path)"
      >
        <!-- rtl puts the ellipsis on the left, so a long path keeps its last folders; bdi keeps the text itself in order -->
        <span v-if="machine" class="mr-1.5 shrink-0 rounded-sm bg-sunken px-1.5 font-sans text-[11px] text-muted">{{ machine }}</span>
        <span class="min-w-0 truncate text-left text-faint [direction:rtl]"><bdi>{{ folder }}</bdi></span>
        <span class="shrink-0 font-semibold text-fg">{{ name }}</span>
      </button>
      <span v-if="view" class="shrink-0 rounded-sm bg-sunken px-1.5 py-px font-mono text-[11px] text-muted">{{ formatSize(view.size) }}</span>
      <span class="flex-1" />
      <div v-if="markdown" class="flex shrink-0 rounded-md border border-line bg-sunken p-0.5" role="group">
        <button
          v-for="mode in ['preview', 'source'] as const"
          :key="mode"
          type="button"
          :class="[segment, markdownMode === mode ? 'bg-surface text-fg shadow-sm' : 'text-muted hover:text-fg']"
          :aria-pressed="markdownMode === mode"
          @click="markdownMode = mode"
        >
          {{ t(`files.${mode}`) }}
        </button>
      </div>
      <button type="button" :class="iconBtn" :aria-label="t('files.refresh')" :data-tip="t('files.refresh')" :disabled="loading" @click="load">
        <span v-if="loading && view" class="mark mark-working" aria-hidden="true" />
        <Icon v-else name="refresh" :size="14" />
      </button>
    </header>

    <p v-if="error" class="m-4 rounded-lg border border-error-border bg-error-tint px-3.5 py-2.5 text-[13.5px] text-error" role="alert">{{ error }}</p>
    <p v-else-if="!view" class="p-4 text-[13px] text-faint">{{ t('files.loading') }}</p>

    <template v-else>
      <p v-if="view.kind === 'text' && view.truncated" class="shrink-0 border-b border-waiting-border bg-waiting-tint px-4 py-1.5 text-[12.5px] text-waiting-ink">
        {{ t('files.truncated', { size: formatSize(shownBytes) }) }}
      </p>

      <div v-if="view.kind === 'text' && !showSource" class="scroll-thin min-h-0 flex-1 overflow-y-auto">
        <div class="mx-auto max-w-[820px] px-8 py-6 text-[14.5px] leading-[1.7] text-fg max-md:px-4">
          <Markdown :text="view.text" :file="markdownFile" @open-file="(p) => emit('openFile', p)" />
        </div>
      </div>

      <div v-else-if="view.kind === 'text'" class="scroll-thin min-h-0 flex-1 overflow-auto bg-code">
        <div class="flex min-w-max items-start font-mono text-[12.5px] leading-[1.6]">
          <pre
            class="sticky left-0 z-[1] m-0 shrink-0 border-r border-line bg-code py-3 pr-3 pl-4 text-right text-faint select-none"
            aria-hidden="true"
          >{{ lineNumbers }}</pre>
          <pre class="m-0 flex-1 px-4 py-3 whitespace-pre text-fg"><code class="hljs" v-html="highlighted" /></pre>
        </div>
      </div>

      <ImageView v-else-if="view.kind === 'image'" :key="imageUrl" :src="imageUrl" :name="name" :size="view.size" />

      <div v-else class="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center">
        <Icon name="file" :size="28" class="text-faint" />
        <p class="text-[13.5px] text-muted">
          {{ view.kind === 'binary' ? t('files.binary') : t('files.tooLarge', { size: formatSize(view.size), limit: formatSize(view.limit) }) }}
        </p>
      </div>
    </template>
  </section>
</template>
