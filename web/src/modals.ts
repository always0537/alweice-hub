import { computed, onBeforeUnmount, ref } from 'vue'

const count = ref(0)

export const isModalOpen = computed(() => count.value > 0)

export function useCountedModal(): void {
  count.value++
  onBeforeUnmount(() => count.value--)
}
