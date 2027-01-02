<script setup lang="ts">
import { computed } from 'vue'
import { useRouter } from 'vue-router'
import { useDeviceList } from '../../deviceList'
import { signOut } from '../../signOut'
import { texts } from '../../texts'
import { type Theme, useTheme } from '../../theme'
import Btn from '../ui/Btn.vue'
import Icon from '../ui/Icon.vue'
import type { IconName } from '../ui/icons'
import FingerprintSetup from './FingerprintSetup.vue'
import NotificationSwitch from './NotificationSwitch.vue'

const router = useRouter()
const theme = useTheme()
const THEMES: { id: Theme; icon: IconName }[] = [
  { id: 'monokai', icon: 'moon' },
  { id: 'light', icon: 'sun' },
]

const { devices, loadFailed, load } = useDeviceList()
const mine = computed(() => devices.value?.find((d) => d.thisDevice) ?? null)

const LISTED = [
  { id: 'notifications', label: texts.notifications },
  { id: 'fingerprint', label: texts.fingerprintUnlock },
] as const

const LICENSES = [
  { href: '/api/licenses', label: texts.licensesOfHub },
  { href: '/THIRD-PARTY-LICENSES.txt', label: texts.licensesOfWebApp },
]

const row = 'flex gap-x-4 gap-y-2 px-3.5 py-3 max-md:flex-col md:items-baseline'
const label = 'text-[13px] leading-[30px] font-medium md:w-36 md:shrink-0'
const line = 'text-[13px] leading-[30px]'
</script>

<template>
  <div class="divide-y divide-line rounded-lg border border-line">
    <div :class="row" data-test="this-device-theme">
      <h4 id="theme-label" :class="label">{{ texts.theme }}</h4>
      <div
        role="group"
        aria-labelledby="theme-label"
        class="inline-flex gap-0.5 self-start rounded-lg border border-line bg-sunken p-0.5"
      >
        <button
          v-for="{ id, icon } in THEMES"
          :key="id"
          type="button"
          class="inline-flex h-[26px] items-center gap-1.5 rounded-md px-2.5 text-[13px] transition-colors duration-100 hover:text-fg motion-reduce:transition-none"
          :class="theme === id ? 'bg-surface font-medium text-fg shadow-sm' : 'text-muted'"
          :aria-pressed="theme === id"
          :data-test="`theme-${id}`"
          @click="theme = id"
        >
          <Icon :name="icon" :size="14" />
          {{ texts.themeName[id] }}
        </button>
      </div>
    </div>

    <div v-for="{ id, label: name } in LISTED" :key="id" :class="row" :data-test="`this-device-${id}`">
      <h4 :class="label">{{ name }}</h4>
      <div class="flex min-w-0 flex-1 flex-col items-start gap-2">
        <template v-if="loadFailed">
          <p class="text-[13px] text-error">{{ texts.devicesLoadFailed }}</p>
          <Btn size="sm" data-test="this-device-retry" @click="load">{{ texts.retry }}</Btn>
        </template>
        <p v-else-if="devices === null" :class="[line, 'text-muted']" data-test="this-device-loading">
          {{ texts.loading }}
        </p>
        <NotificationSwitch v-else-if="id === 'notifications' && mine" @switched="load" />
        <template v-else-if="mine">
          <p v-if="mine.passkey" :class="line" data-test="fingerprint-on">{{ texts.fingerprintOn }}</p>
          <FingerprintSetup v-else @done="load" />
        </template>
      </div>
    </div>

    <div :class="row" data-test="licenses">
      <h4 :class="label">{{ texts.licenses }}</h4>
      <div :class="[line, 'flex flex-wrap gap-x-4']">
        <a
          v-for="{ href, label: name } in LICENSES"
          :key="href"
          :href="href"
          target="_blank"
          rel="noopener noreferrer"
          class="text-accent hover:underline"
        >
          {{ name }}
        </a>
      </div>
    </div>

    <div :class="row">
      <Btn size="sm" class="self-start" data-test="sign-out" @click="signOut(router)">
        <Icon name="signOut" :size="14" />
        {{ texts.signOut }}
      </Btn>
    </div>
  </div>
</template>
