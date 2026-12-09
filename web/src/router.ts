import { createRouter, createWebHistory, type RouterHistory } from 'vue-router'
import LoginView from './views/LoginView.vue'
import AgentsView from './views/AgentsView.vue'
import SessionView from './views/SessionView.vue'

// `/` draws nothing itself: App.vue shows the empty state there (and for an address whose
// conversation is not on the list).
const Nothing = { render: () => null }

export function makeRouter(history: RouterHistory = createWebHistory()) {
  return createRouter({
    history,
    routes: [
      { path: '/', component: Nothing },
      { path: '/login', component: LoginView },
      { path: '/agents', component: AgentsView },
      { path: '/sessions/:id', component: SessionView },
      { path: '/:rest(.*)*', redirect: '/' },
    ],
  })
}
