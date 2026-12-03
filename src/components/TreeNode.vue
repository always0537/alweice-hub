<script setup lang="ts">
import { computed } from 'vue';
import { useI18n } from 'vue-i18n';
import { fileKey } from '../files';
import type { FileEntry } from '../types';
import Icon from './Icon.vue';

export interface Listing {
  entries?: FileEntry[];
  error?: string;
  loading: boolean;
}

const props = defineProps<{
  machineId: string;
  entry: FileEntry;
  depth: number;
  /** By absolute path */
  listings: Record<string, Listing>;
  /** Keys from fileKey() */
  expanded: Set<string>;
  active: string | null;
}>();
const emit = defineEmits<{ toggle: [key: string, path: string]; open: [key: string, pin: boolean] }>();
const { t } = useI18n();

const key = computed(() => fileKey(props.machineId, props.entry.path));
const open = computed(() => props.entry.dir && props.expanded.has(key.value));
const listing = computed(() => props.listings[props.entry.path]);
const selected = computed(() => props.active === key.value);
const pad = (depth: number) => ({ paddingLeft: `${8 + depth * 14}px` });
</script>

<template>
  <li role="treeitem" :aria-expanded="entry.dir ? open : undefined" :aria-selected="entry.dir ? undefined : selected">
    <button
      type="button"
      class="flex h-[26px] w-full items-center gap-1.5 rounded-md pr-2 text-left text-[13px] transition-colors duration-75"
      :class="selected ? 'bg-accent-tint text-fg' : 'text-fg-2 hover:bg-sunken hover:text-fg'"
      :style="pad(depth)"
      :data-tip="entry.name.length > 28 ? entry.name : undefined"
      @click="entry.dir ? emit('toggle', key, entry.path) : emit('open', key, false)"
      @dblclick="!entry.dir && emit('open', key, true)"
    >
      <Icon
        v-if="entry.dir"
        name="chevron"
        :size="12"
        class="text-faint transition-transform duration-150 motion-reduce:transition-none"
        :class="open ? 'rotate-90' : ''"
      />
      <span v-else class="w-3 shrink-0" />
      <span v-if="entry.dir && open && listing?.loading" class="grid size-3.5 shrink-0 place-items-center" aria-hidden="true">
        <span class="mark mark-working" />
      </span>
      <Icon v-else :name="entry.dir ? 'folder' : 'file'" :size="14" :class="selected ? 'text-accent' : 'text-faint'" />
      <span class="min-w-0 truncate">{{ entry.name }}</span>
    </button>
    <ul v-if="open" role="group">
      <li v-if="listing?.error" class="py-1 pr-2 text-[12px] text-error" :style="pad(depth + 1)">{{ listing.error }}</li>
      <li v-else-if="listing?.entries?.length === 0" class="py-1 pr-2 text-[12px] text-faint italic" :style="pad(depth + 1)">
        {{ t('files.empty') }}
      </li>
      <TreeNode
        v-for="child in listing?.entries"
        :key="child.path"
        :machine-id="machineId"
        :entry="child"
        :depth="depth + 1"
        :listings="listings"
        :expanded="expanded"
        :active="active"
        @toggle="(k, p) => emit('toggle', k, p)"
        @open="(k, pin) => emit('open', k, pin)"
      />
    </ul>
  </li>
</template>
