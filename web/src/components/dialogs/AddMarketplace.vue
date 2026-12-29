<script setup lang="ts">
// Adding a marketplace: its address, and under it what became of the ones asked for, which a job
// downloads. A failed one stays there for as long as the core keeps it.
import { computed, ref, useId } from 'vue'
import { failureText } from '../../pluginFailures'
import {
  isUnfinished,
  jobText,
  type PluginsContext,
  usePluginRequest,
  waitingButton,
} from '../../pluginView'
import { addMarketplace } from '../../plugins'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import PluginFailure from './PluginFailure.vue'

const { context } = defineProps<{ context: PluginsContext }>()

const inputId = useId()
const url = ref('')
const { busy, refused, run } = usePluginRequest(() => context)
const noGit = computed(() => context.followed.state.list?.git === false)

function submit() {
  if (noGit.value) return
  void run('add_marketplace', async () => {
    const sent = url.value
    const job = await addMarketplace(context.machine, sent)
    if (url.value === sent) url.value = ''
    return job
  })
}

const jobs = computed(() =>
  context.followed.state.jobs
    .filter((job) => job.kind === 'add_marketplace')
    .map((job) => {
      const failure = job.error && failureText(job.error, context.machineName)
      return {
        id: job.id,
        url: job.url ?? '',
        doing: isUnfinished(job) ? jobText(job) : null,
        failure: failure && {
          text: texts.marketplaceAddFailed(job.url ?? '', failure.text),
          detail: failure.detail,
        },
      }
    }),
)
</script>

<template>
  <div class="flex flex-col gap-1.5">
    <form class="flex flex-col gap-1.5" data-test="marketplace-form" @submit.prevent="submit">
      <label :for="inputId" class="text-[13px] font-medium text-fg-2">
        {{ texts.addMarketplace }}
      </label>
      <div class="flex gap-1.5">
        <input
          :id="inputId"
          v-model="url"
          class="h-8 w-full min-w-0 rounded-lg border border-line bg-bg px-2.5 text-[13px] text-fg placeholder:text-muted focus:border-accent focus:outline-none"
          :placeholder="texts.marketplacePlaceholder"
          autocomplete="off"
          autocapitalize="off"
          spellcheck="false"
          data-test="marketplace-url"
        />
        <Btn
          type="submit"
          :class="waitingButton"
          :disabled="noGit"
          :aria-disabled="busy || undefined"
          data-test="marketplace-add"
        >
          {{ texts.add }}
        </Btn>
      </div>
    </form>
    <p v-if="noGit" class="text-xs text-fg-2" data-test="no-git">
      {{ texts.gitNotInstalled(context.machineName) }}
    </p>
    <PluginFailure v-if="refused" :text="refused.text" :detail="refused.detail" />
    <template v-for="job in jobs" :key="job.id">
      <PluginFailure
        v-if="job.failure"
        :text="job.failure.text"
        :detail="job.failure.detail"
      />
      <p v-else class="text-xs text-muted" role="status" data-test="marketplace-adding">
        <span class="break-all">{{ job.url }}</span> · {{ job.doing }}
      </p>
    </template>
  </div>
</template>
