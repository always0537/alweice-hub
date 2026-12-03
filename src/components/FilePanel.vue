<script setup lang="ts">
import { computed, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { machineLabel } from '../i18n';
import hljs from 'highlight.js/lib/common';
import type { FileNode, Machine, Session } from '../types';
import CopyBtn from './CopyBtn.vue';
import Icon from './Icon.vue';
import TreeNode from './TreeNode.vue';

// Not mounted until it is connected to real files
defineProps<{ root: FileNode; session: Session; host: Machine }>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();

const selected = ref<{ node: FileNode; path: string } | null>(null);
const treeCollapsed = ref(false);

const content = computed(() => selected.value?.node.content);
const highlighted = computed(() => {
  const node = selected.value?.node;
  if (!node || node.content === undefined) return '';
  const ext = node.name.split('.').pop() ?? '';
  // hljs output is escaped; plain text must be escaped here
  return hljs.getLanguage(ext) ? hljs.highlight(node.content, { language: ext }).value : escapeHtml(node.content);
});
const lineCount = computed(() => {
  if (content.value === undefined) return 0;
  const text = content.value.replace(/\n$/, '');
  return text === '' ? 1 : text.split('\n').length;
});

function escapeHtml(s: string) {
  return s.replace(/[&<>]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' })[c]!);
}
</script>

<template>
  <aside
    class="flex min-h-0 flex-col border-l border-line bg-surface max-lg:fixed max-lg:inset-y-0 max-lg:right-0 max-lg:z-20 max-lg:w-[min(400px,92vw)] max-lg:shadow-drawer"
    :aria-label="t('files.title')"
  >
    <header class="flex items-center gap-2 border-b border-line py-2.5 pr-2.5 pl-4">
      <div class="flex min-w-0 flex-1 flex-col">
        <span class="text-sm font-semibold text-fg">{{ t('files.title') }}</span>
        <span class="truncate font-mono text-[11.5px] text-muted" :data-tip="session.cwd">{{ machineLabel(host) }}: {{ session.cwd }}</span>
      </div>
      <button
        type="button"
        class="inline-flex h-[30px] items-center gap-1 rounded-lg border border-transparent px-2 text-xs font-medium whitespace-nowrap text-muted hover:border-line hover:bg-surface-hover hover:text-fg"
        :aria-expanded="!treeCollapsed"
        @click="treeCollapsed = !treeCollapsed"
      >
        <Icon name="chevron" :size="13" class="transition-transform duration-150 motion-reduce:transition-none" :class="treeCollapsed ? '' : 'rotate-90'" />
        <span>{{ treeCollapsed ? t('files.expand') : t('files.collapse') }}</span>
      </button>
      <button
        type="button"
        class="inline-grid size-[30px] place-items-center rounded-lg text-muted hover:bg-sunken hover:text-fg"
        :aria-label="t('files.close')"
        @click="emit('close')"
      >
        <Icon name="close" />
      </button>
    </header>

    <div v-if="!treeCollapsed" class="scroll-thin shrink grow-0 basis-[42%] overflow-y-auto border-b border-line p-1.5" role="tree" :aria-label="root.name">
      <TreeNode
        v-for="n in root.children"
        :key="n.name"
        :node="n"
        :path="n.name"
        :depth="0"
        :selected="selected?.path"
        @open="(node, path) => (selected = { node, path })"
      />
    </div>

    <section class="scroll-thin min-h-0 flex-1 overflow-auto bg-code" :aria-label="t('files.content')">
      <p v-if="!selected" class="px-4 py-[18px] text-[13px] text-faint">{{ t('files.pick') }}</p>
      <template v-else>
        <div class="sticky top-0 left-0 z-[2] flex items-center gap-2 border-b border-line bg-surface py-[7px] pr-2.5 pl-3.5 text-xs text-muted">
          <span class="min-w-0 truncate font-mono text-fg" :data-tip="selected.path">{{ selected.path }}</span>
          <span v-if="selected.node.size" class="ml-auto shrink-0 rounded-sm bg-sunken px-1.5 py-px font-mono text-[11px]">{{ selected.node.size }}</span>
          <CopyBtn v-if="content !== undefined" :text="content" :label="t('files.copy')" />
        </div>
        <p v-if="content === undefined" class="px-4 py-[18px] text-[13px] text-faint">{{ t('files.binary') }}</p>
        <div v-else class="flex min-w-max items-start font-mono text-[12.5px] leading-[1.6]">
          <div
            class="sticky left-0 z-[1] flex min-w-11 shrink-0 flex-col border-r border-line bg-code py-2.5 pr-2.5 pl-3 text-right text-faint select-none"
            aria-hidden="true"
          >
            <span v-for="n in lineCount" :key="n">{{ n }}</span>
          </div>
          <pre class="m-0 flex-1 px-3.5 py-2.5 whitespace-pre text-fg"><code v-html="highlighted" /></pre>
        </div>
      </template>
    </section>
  </aside>
</template>
