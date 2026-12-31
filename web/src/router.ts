import { defineComponent, onMounted } from 'vue'
import { createRouter, createWebHistory, useRouter, type RouterHistory } from 'vue-router'
import { keepAnswer } from './services'
import { session } from './session'
import { openAgentSettings } from './ui'
import LoginView from './views/LoginView.vue'

const Nothing = { render: () => null }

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

export function makeRouter(history: RouterHistory = createWebHistory()) {
  return createRouter({
    history,
    routes: [
      { path: '/', component: Nothing },
      { path: '/login', component: LoginView },
      { path: '/agents', component: AgentsAddress },
      {
        // The query has a sign-in code: it leaves the address bar and the history at once, and a
        // page loaded again must not send it a second time.
        path: '/services/callback',
        component: Nothing,
        beforeEnter: (to) => {
          keepAnswer(to.query)
          return { path: '/', replace: true }
        },
      },
      { path: '/sessions/:id', component: Nothing },
      { path: '/m/:machine/sessions/:id', component: Nothing },
      { path: '/terminals/:id', component: Nothing },
      { path: '/m/:machine/terminals/:id', component: Nothing },
      { path: '/files/:code', component: Nothing },
      { path: '/m/:machine/files/:code', component: Nothing },
      { path: '/:rest(.*)*', redirect: '/' },
    ],
  })
}
