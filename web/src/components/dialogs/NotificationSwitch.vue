<script setup lang="ts">
import { computed } from 'vue'
import { notificationState, notificationsBlocked, turnOff, turnOn } from '../../notifications'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'

const emit = defineEmits<{ switched: [] }>()

const whyNot = computed(() => {
  switch (notificationState.status) {
    case 'unsupported':
      return texts.notificationsUnsupported
    case 'needs_https':
      return texts.notificationsNeedHttps
    case 'ios_home_screen':
      return texts.notificationsIosHomeScreen
    case 'blocked':
      return texts.notificationsBlocked
    default:
      return null
  }
})

const stopped = computed(() => notificationState.status === 'stopped')
const stoppedAndBlocked = computed(() => stopped.value && notificationsBlocked())
const showsOff = computed(
  () =>
    notificationState.busy === 'off' ||
    (notificationState.status === 'on' && notificationState.busy !== 'on'),
)

async function switchOn() {
  await turnOn()
  if (notificationState.status === 'on' && notificationState.error === null) emit('switched')
}

async function switchOff() {
  await turnOff()
  if (notificationState.status === 'off' && notificationState.error === null) emit('switched')
}
</script>

<template>
  <div class="flex flex-col items-start gap-1.5" data-test="device-notifications-area">
    <p v-if="whyNot" class="text-xs text-fg-2" data-test="notifications-why">{{ whyNot }}</p>
    <template v-else>
      <p v-if="stopped" class="text-xs text-fg-2" data-test="notifications-stopped">
        {{ stoppedAndBlocked ? `${texts.notificationsStopped} ${texts.notificationsBlocked}` : texts.notificationsStopped }}
      </p>
      <Btn
        v-if="showsOff"
        size="sm"
        :disabled="notificationState.busy !== null"
        data-test="notifications-turn-off"
        @click="switchOff"
      >
        {{ texts.turnOffNotifications }}
      </Btn>
      <Btn
        v-else-if="!stoppedAndBlocked"
        size="sm"
        :disabled="notificationState.busy !== null"
        data-test="notifications-turn-on"
        @click="switchOn"
      >
        {{ notificationState.busy === 'on' ? texts.turningOnNotifications : texts.turnOnNotifications }}
      </Btn>
      <p
        v-if="notificationState.error"
        class="text-xs text-error"
        role="alert"
        data-test="notifications-error"
      >
        {{ notificationState.error }}
      </p>
    </template>
  </div>
</template>
