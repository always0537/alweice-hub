import { createApp } from 'vue'
import '@fontsource/ibm-plex-sans/400.css'
import '@fontsource/ibm-plex-sans/500.css'
import '@fontsource/ibm-plex-sans/600.css'
import '@fontsource/ibm-plex-mono/400.css'
import '@fontsource/ibm-plex-mono/500.css'
import '@fontsource/noto-sans-tc/400.css'
import '@fontsource/noto-sans-tc/500.css'
import '@fontsource/noto-sans-tc/700.css'
import App from './App.vue'
import { makeRouter } from './router'
import { texts } from './texts'
import { initTheme } from './theme'
import './style.css'

document.title = texts.appName
// Before mounting, so the first paint already has the theme's colors.
initTheme()
createApp(App).use(makeRouter()).mount('#app')
