import { onMounted, ref } from 'vue'
import { listDevices, type Device } from './api'
import { noteListAsked, refresh as refreshNotifications } from './notifications'
import { session } from './session'

export function useDeviceList() {
  const devices = ref<Device[] | null>(null)
  const loadFailed = ref(false)

  async function load() {
    loadFailed.value = false
    try {
      noteListAsked()
      devices.value = await listDevices()
    } catch {
      if (session.signedIn) loadFailed.value = true
      return
    }
    const mine = devices.value.find((d) => d.thisDevice)
    if (mine) void refreshNotifications(mine.notifications ?? false)
  }

  onMounted(load)
  return { devices, loadFailed, load }
}
