<script setup lang="ts">
import { ref } from 'vue';
import type { FileNode } from '../types';
import Icon from './Icon.vue';

const props = defineProps<{ node: FileNode; path: string; depth: number; selected?: string }>();
const emit = defineEmits<{ open: [node: FileNode, path: string] }>();

const open = ref(props.depth === 0 && props.node.name === 'src');
const pad = { paddingLeft: `${0.5 + props.depth * 0.9}rem` };
const row = 'flex w-full items-center gap-1.5 rounded-sm py-1 pr-2 text-left text-[13px] text-fg hover:bg-sunken';
</script>

<template>
  <div v-if="node.type === 'dir'" role="treeitem" :aria-expanded="open">
    <button type="button" :class="row" :style="pad" @click="open = !open">
      <Icon name="chevron" class="text-faint transition-transform duration-150 motion-reduce:transition-none" :class="open ? 'rotate-90' : ''" />
      <Icon name="folder" class="text-faint" />
      <span class="min-w-0 truncate">{{ node.name }}</span>
    </button>
    <div v-if="open" role="group">
      <TreeNode
        v-for="c in node.children"
        :key="c.name"
        :node="c"
        :path="`${path}/${c.name}`"
        :depth="depth + 1"
        :selected="selected"
        @open="(n, p) => emit('open', n, p)"
      />
    </div>
  </div>

  <div v-else role="treeitem" :aria-selected="selected === path">
    <button
      type="button"
      :class="[row, selected === path ? 'bg-accent-tint font-medium' : '']"
      :style="pad"
      @click="emit('open', node, path)"
    >
      <span class="inline-block w-4 shrink-0" />
      <Icon name="file" :class="selected === path ? 'text-accent' : 'text-faint'" />
      <span class="min-w-0 truncate">{{ node.name }}</span>
    </button>
  </div>
</template>
