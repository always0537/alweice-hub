<script setup lang="ts">
// The files a turn changed, as the last thing of the turn: a title with how many files and the
// lines added and removed (summed over the files that have a diff), then one row per file with its
// path and its lines added and removed. A row opens to the file's diffs in this turn, in time
// order; a file with a change without a diff shows only its path and does not open. Which files
// count, and their counts, come from `layoutTurns`; this only draws them. Paths and diffs are
// shown as text, never as HTML. In a conversation, a row whose file exists on its machine has an
// Open file button beside it (not inside: a click on it must not open the row).
import { computed, ref } from 'vue'
import type { Item, ToolDiff } from '../../api'
import { useOpenButtons } from '../../files/openButtons'
import { texts } from '../../texts'
import { touchPrimary } from '../../touch'
import Icon from '../ui/Icon.vue'
import DiffView from './DiffView.vue'
import type { ChangedFile } from './turns'

const props = defineProps<{
  files: ChangedFile[]
  /** The conversation's items: `files[].diffs` are positions in them. */
  items: Item[]
}>()

const sum = (pick: (f: ChangedFile) => number | null) =>
  props.files.reduce((n, f) => n + (pick(f) ?? 0), 0)
const added = computed(() => sum((f) => f.added))
const removed = computed(() => sum((f) => f.removed))

/** The diff of the tool item at `index` (always one with a diff). */
function diffAt(index: number): ToolDiff | null {
  const item = props.items[index]
  return item?.type === 'tool' ? (item.diff ?? null) : null
}

const canOpen = (f: ChangedFile) => f.added !== null && f.diffs.length > 0

/** The paths of the rows that are open; every row starts closed. */
const open = ref(new Set<string>())

const list = ref<HTMLElement | null>(null)
const buttons = useOpenButtons(
  () => props.files.map((f) => f.path),
  () => [...(list.value?.querySelectorAll(':scope > [data-test=changed-file]') ?? [])],
)

function toggle(path: string) {
  const next = new Set(open.value)
  if (!next.delete(path)) next.add(path)
  open.value = next
}
</script>

<template>
  <li v-if="files.length" class="flex min-w-0 flex-col" data-test="changed-files">
    <div class="overflow-hidden rounded-lg border border-line">
      <p
        class="m-0 flex min-h-[30px] items-center gap-2 px-3 text-[14px] text-fg-2"
        data-test="changed-files-title"
      >
        <span>{{ texts.changedFiles(files.length) }}</span>{{ ' ' }}<span
          v-if="added || removed"
          class="flex items-center gap-1.5 font-mono text-xs"
          role="img"
          :aria-label="texts.diffStat(added, removed)"
        ><span v-if="added" class="text-add-ink">+{{ added }}</span>{{ ' ' }}<span v-if="removed" class="text-del-ink">−{{ removed }}</span></span>
      </p>
      <ul ref="list" class="m-0 list-none p-0">
        <li
          v-for="f in files"
          :key="f.path"
          class="flex min-w-0 flex-col border-t border-line"
          data-test="changed-file"
        >
          <div class="group/file flex min-w-0 items-center">
            <component
              :is="canOpen(f) ? 'button' : 'div'"
              :type="canOpen(f) ? 'button' : undefined"
              class="flex min-h-[28px] min-w-0 flex-1 items-center gap-2 px-3 text-left text-[13px] focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none focus-visible:ring-inset"
              :class="canOpen(f) ? 'cursor-pointer' : 'cursor-default'"
              :aria-expanded="canOpen(f) ? open.has(f.path) : undefined"
              data-test="changed-file-toggle"
              @click="canOpen(f) && toggle(f.path)"
            >
              <span
                class="min-w-0 truncate font-mono text-fg-2 transition-colors duration-100"
                :class="canOpen(f) ? 'group-hover/file:text-fg' : ''"
                :data-tip="f.path"
                data-test="changed-file-path"
                >{{ f.path }}</span
              >
              <span class="ml-auto flex shrink-0 items-center gap-1.5 pl-2 font-mono text-xs">
                <span
                  v-if="f.added || f.removed"
                  class="flex items-center gap-1.5"
                  role="img"
                  :aria-label="texts.diffStat(f.added ?? 0, f.removed ?? 0)"
                  data-test="changed-file-stat"
                >
                  <span v-if="f.added" class="text-add-ink">+{{ f.added }}</span>
                  <span v-if="f.removed" class="text-del-ink">−{{ f.removed }}</span>
                </span>
                <Icon
                  v-if="canOpen(f)"
                  name="chevron"
                  :size="13"
                  class="text-faint transition-transform duration-150 motion-reduce:transition-none"
                  :class="open.has(f.path) ? 'rotate-90' : ''"
                />
              </span>
            </component>
            <button
              v-if="buttons.openable(f.path)"
              type="button"
              class="mr-2 flex size-6 shrink-0 cursor-pointer items-center justify-center rounded text-faint transition-opacity duration-100 hover:bg-sunken hover:text-fg focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none motion-reduce:transition-none"
              :class="[
                buttons.exists(f.path) ? '' : 'invisible',
                touchPrimary()
                  ? ''
                  : 'opacity-0 group-focus-within/file:opacity-100 group-hover/file:opacity-100',
              ]"
              :aria-label="texts.openFile"
              :data-tip="texts.openFile"
              data-test="changed-file-open"
              @click="buttons.open(f.path)"
            >
              <Icon name="file" :size="13" />
            </button>
          </div>
          <div
            v-if="canOpen(f) && open.has(f.path)"
            class="flex flex-col divide-y divide-line border-t border-line bg-code"
            data-test="changed-file-body"
          >
            <template v-for="i in f.diffs" :key="i">
              <DiffView v-if="diffAt(i)" :diff="diffAt(i)!" />
            </template>
          </div>
        </li>
      </ul>
    </div>
  </li>
</template>
