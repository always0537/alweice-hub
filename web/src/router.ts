import { defineComponent, h, onMounted } from 'vue'
import {
  createRouter,
  createWebHistory,
  useRoute,
  useRouter,
  type RouterHistory,
} from 'vue-router'
import { selectedMachine } from './selected'
import { session } from './session'
import { openAgentSettings } from './ui'
import LoginView from './views/LoginView.vue'
import ConversationView from './components/conversation/ConversationView.vue'
import { currentPart } from './workspace/tabs'

// `/` draws nothing itself: App.vue shows the empty state there (and for an address whose
// conversation is not on the list). Nor does a file's address (PRD-37): a file's tab is drawn by
// App.vue whatever the address is, as its code may still be asked for (`FileTabPage`).
const Nothing = { render: () => null }

/**
 * The old agent page's address: once signed in, it opens Agent settings over `/`. It stays a
 * route of its own; the catch-all would send it to `/` before anything could open the dialog.
 * Signed out, it does nothing: App.vue sends the address to /login.
 */
const AgentsAddress = defineComponent({
  setup() {
    const router = useRouter()
    onMounted(() => {
      if (!session.signedIn) return
      openAgentSettings()
      void router.replace('/')
    })
    return () => null
  },
})

/** The conversation on the address. */
const ConversationAddress = defineComponent({
  setup() {
    const route = useRoute()
    return () =>
      h(ConversationView, {
        machine: selectedMachine(route),
        id: String(route.params.id),
        part: currentPart.value,
      })
  },
})

export function makeRouter(history: RouterHistory = createWebHistory()) {
  return createRouter({
    history,
    routes: [
      { path: '/', component: Nothing },
      { path: '/login', component: LoginView },
      { path: '/agents', component: AgentsAddress },
      { path: '/sessions/:id', component: ConversationAddress },
      // A conversation of another machine (PRD-33).
      { path: '/m/:machine/sessions/:id', component: ConversationAddress },
      // A file of this machine or another (PRD-37): the code stands for its path.
      { path: '/files/:code', component: Nothing },
      { path: '/m/:machine/files/:code', component: Nothing },
      { path: '/:rest(.*)*', redirect: '/' },
    ],
  })
}
