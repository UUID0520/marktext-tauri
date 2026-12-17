import type { RouteRecordRaw } from 'vue-router'

const PREFERENCE_CATEGORY_IDS = [
  'general',
  'appearance',
  'editor',
  'files',
  'markdown',
  'images',
  'keybindings'
] as const

const App = () => import('@/pages/app.vue')
const Preference = () => import('@/pages/preference.vue')
const CategoryPage = () => import('@/prefComponents/categoryPage.vue')
const Markdown = () => import('@/prefComponents/markdown/index.vue')
const Keybindings = () => import('@/prefComponents/keybindings/index.vue')

const parseSettingsPage = (type: string | null | undefined): string => {
  const category = type?.split('/')[1]
  const matched = PREFERENCE_CATEGORY_IDS.find((id) => id === category) ?? 'general'
  return `/preference/${matched}`
}

const routes = (type: string | null | undefined): RouteRecordRaw[] => [
  {
    path: '/',
    redirect: type === 'editor' ? '/editor' : parseSettingsPage(type)
  },
  { path: '/editor', component: App },
  {
    path: '/preference',
    component: Preference,
    children: [
      { path: '', redirect: '/preference/general' },
      ...PREFERENCE_CATEGORY_IDS.map((categoryId) => ({
        path: categoryId,
        name: categoryId,
        component:
          categoryId === 'markdown'
            ? Markdown
            : categoryId === 'keybindings'
              ? Keybindings
              : CategoryPage,
        props: { category: categoryId }
      }))
    ]
  }
]

export default routes
