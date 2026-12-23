import { createApp } from 'vue'
import '@fontsource/ibm-plex-sans/400.css'
import '@fontsource/ibm-plex-sans/500.css'
import '@fontsource/ibm-plex-sans/600.css'
import '@fontsource/jetbrains-mono/400.css'
import '@fontsource/jetbrains-mono/500.css'
import App from './App.vue'
import { makeRouter } from './router'
import { startLockWatch } from './lock'
import { startSeenReporter } from './sessions'
import { registerServiceWorker, startSwBridge } from './swBridge'
import { texts } from './texts'
import { initTheme } from './theme'
import { startDrags } from './windows/drag'
import { startFind } from './windows/find'
import { startLife } from './windows/life'
import { decideMe } from './windows/me'
import { startMoves } from './windows/move'
import { startRecords } from './windows/records'
import { startRestore } from './windows/restore'
import { startScreens } from './windows/screens'
import './style.css'

document.title = texts.appName
// Before mounting, so the first paint already has the theme's colors.
initTheme()
registerServiceWorker()
const mayMount = decideMe()
const router = makeRouter()
startSeenReporter()
startSwBridge(router)
startLockWatch()
void mayMount.then(() => {
  // Before App, whose setup looks at the address.
  void startFind()
  createApp(App).use(router).mount('#app')
  void startRecords()
  void startLife()
  void startMoves()
  void startDrags()
  void startScreens()
  void startRestore()
})
