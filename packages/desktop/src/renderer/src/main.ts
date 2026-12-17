import { createApp, type App } from 'vue'
import { createRouter, createWebHashHistory } from 'vue-router'
import { installPlatformRuntime } from './platform'
import { registerElementPlus } from './plugins/elementPlus'
import bootstrapRenderer from './bootstrap'
import pinia from './store'
import './assets/symbolIcon'

import i18nPlugin from './i18n'

import services from './services/index'
import routes from './router'
import Main from './Main.vue'

import './assets/styles/index.css'
import './assets/styles/printService.css'

installPlatformRuntime()

window.marktext = {}
bootstrapRenderer()

const app: App<Element> = createApp(Main)

registerElementPlus(app)

const envType = window.marktext?.env?.type as string | undefined

const router = createRouter({
  history: createWebHashHistory(),
  // Use hash routing for packaged desktop URLs.
  routes: routes(envType)
})

app.use(router)
app.use(pinia)
app.use(i18nPlugin)

;(services as unknown as Array<Record<string, unknown> & { name: string }>).forEach((s) => {
  app.config.globalProperties['$' + s.name] = s[s.name]
})

app.mount('#app')
