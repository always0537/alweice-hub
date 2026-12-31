<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { hostOf, obstaclesOf, type Pull, type PullDetails, readDetails } from '../../pulls'
import { texts } from '../../texts'
import PersonMark from './PersonMark.vue'
import { tones } from './tones'

const { pull } = defineProps<{ pull: Pull }>()

const details = ref<PullDetails | null>(null)
watch(
  () => pull.head,
  async (head) => {
    const read = await readDetails(pull.key)
    if (head === pull.head) details.value = read
  },
  { immediate: true },
)

const obstacles = computed(() => obstaclesOf(pull))
const builds = { running: 'text-waiting', failed: 'text-error', passed: 'text-add-ink' }
const build = computed(() => {
  if (pull.build === null) return null
  const text = texts.pullBuild[pull.build]
  const isSaid = obstacles.value.some((obstacle) => obstacle.text === text)
  return isSaid ? null : { text, color: builds[pull.build] }
})
const files = computed(() => details.value?.files ?? null)
const added = computed(() => details.value?.added ?? null)
const removed = computed(() => details.value?.removed ?? null)
const hasChanges = computed(() => [files, added, removed].some((n) => n.value !== null))
</script>

<template>
  <div class="flex min-w-0 flex-col gap-1.5 px-3 pb-3 text-xs text-fg-2" data-test="pull-details">
    <p class="truncate" :data-tip="texts.pullBy(pull.author)" data-test="pull-author">
      {{ texts.pullBy(pull.author) }}
    </p>
    <ul v-if="pull.people.length > 0" class="m-0 flex list-none flex-col gap-1.5 p-0">
      <li
        v-for="(person, i) in pull.people"
        :key="i"
        class="flex min-w-0 items-center gap-2"
        data-test="pull-reviewer"
      >
        <span class="grid" aria-hidden="true"><PersonMark :person="person" /></span>
        <span class="min-w-0 truncate" :data-tip="person.name">{{ person.name }}</span>
        <span class="shrink-0 text-muted">{{ texts.reviewerStatus[person.status] }}</span>
      </li>
    </ul>
    <p
      v-for="{ text, tone } in obstacles"
      :key="text"
      class="break-words"
      :class="tones[tone]"
      data-test="pull-obstacle"
    >
      {{ text }}
    </p>
    <p v-if="build" :class="build.color" data-test="pull-build-result">
      {{ build.text }}
    </p>
    <p v-if="hasChanges" class="flex gap-1.5" data-test="pull-changes">
      <span v-if="files !== null">{{ texts.pullFiles(files) }}</span>
      <span v-if="added !== null" class="font-mono text-add-ink">+{{ added }}</span>
      <span v-if="removed !== null" class="font-mono text-del-ink">−{{ removed }}</span>
    </p>
    <div class="flex min-w-0 items-center gap-2">
      <span class="min-w-0 flex-1 truncate text-muted" data-test="pull-host">{{
        hostOf(pull)?.name
      }}</span>
      <a
        v-if="pull.url"
        :href="pull.url"
        target="_blank"
        rel="noopener noreferrer"
        class="inline-flex h-[30px] shrink-0 items-center rounded-lg border border-line bg-surface px-2.5 text-[13px] font-medium text-fg hover:border-line-strong hover:bg-surface-hover"
        data-test="pull-website"
        >{{ texts.openWebsite }}</a
      >
    </div>
  </div>
</template>
