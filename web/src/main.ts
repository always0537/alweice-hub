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
import { decideMe } from './windows/me'
import { startRecords } from './windows/records'
import './style.css'

document.title = texts.appName
// Before mounting, so the first paint already has the theme's colors.
initTheme()
registerServiceWorker()
decideMe()
const router = makeRouter()
startSeenReporter()
startSwBridge(router)
startLockWatch()
createApp(App).use(router).mount('#app')
void startRecords()
