<template>
  <div
    class="pref-container"
    :class="{ 'is-mac': isMac }"
  >
    <title-bar v-if="showCustomTitleBar" />
    <side-bar />
    <div
      class="pref-content"
      :class="{ frameless: titleBarStyle === 'custom' || isMac }"
    >
      <div
        v-if="!showCustomTitleBar"
        class="title-bar"
        :data-tauri-drag-region="titleBarStyle === 'custom' || isMac ? '' : undefined"
      />
      <router-view class="pref-setting" />
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, watch, onMounted, onUnmounted, nextTick } from 'vue'
import { usePreferencesStore } from '@/store/preferences'
import { storeToRefs } from 'pinia'
import TitleBar from '@/prefComponents/common/titlebar.vue'
import SideBar from '@/prefComponents/sideBar/index.vue'
import { addThemeStyle, addCustomStyle } from '@/util/theme'
import { useSettingLocation } from '@/prefComponents/settingLocation'
import { DEFAULT_STYLE } from '@/config'
import { bootInfo, isOsx as isMac, onEvent, sendChannel, webFrame } from '@/platform'

useSettingLocation()
const preferencesStore = usePreferencesStore()

const { theme, customCss, zoom, titleBarStyle } = storeToRefs(preferencesStore)

const showCustomTitleBar = computed(() => !isMac && titleBarStyle.value === 'custom')

watch(theme, (newValue, oldValue) => {
  if (newValue !== oldValue) {
    addThemeStyle(newValue)
  }
})

watch(customCss, (value, oldValue) => {
  if (value !== oldValue) {
    addCustomStyle({ customCss: value })
  }
})

watch(zoom, (zoomValue) => {
  if (typeof zoomValue === 'number' && zoomValue > 0) {
    webFrame.setZoomFactor(zoomValue)
  }
})

let stopUserPreferenceListener: (() => void) | undefined

onUnmounted(() => {
  stopUserPreferenceListener?.()
})

onMounted(() => {
  const bootPreferences = (bootInfo as { preferences?: Record<string, unknown> }).preferences
  const bootUserData = (bootInfo as { userData?: Record<string, unknown> }).userData
  if (bootPreferences) {
    preferencesStore.SET_USER_PREFERENCE(bootPreferences)
    if (bootUserData) {
      preferencesStore.SET_USER_PREFERENCE(bootUserData)
    } else {
      sendChannel('mt::ask-for-user-data')
    }
    stopUserPreferenceListener = onEvent('mt::user-preference', (_e, preferences) => {
      if (preferences && typeof preferences === 'object') {
        preferencesStore.SET_USER_PREFERENCE(preferences as Record<string, unknown>)
      }
    })
  } else {
    preferencesStore.ASK_FOR_USER_PREFERENCE()
  }

  nextTick(() => {
    const state = window.marktext?.initialState ?? DEFAULT_STYLE
    const initialTheme =
      (bootPreferences?.theme as string | undefined) ?? state.theme ?? DEFAULT_STYLE.theme
    addThemeStyle(initialTheme)
    if (customCss.value) {
      addCustomStyle({ customCss: customCss.value })
    }
    if (typeof zoom.value === 'number' && zoom.value > 0) {
      webFrame.setZoomFactor(zoom.value)
    }
  })
})
</script>

<style>
.pref-container {
  --prefSideBarWidth: 220px;

  width: 100vw;
  height: 100vh;
  max-width: 100vw;
  max-height: 100vh;
  position: fixed;
  top: 0;
  left: 0;
  display: flex;
  background: var(--editorBgColor);

  &.is-mac .pref-sidebar {
    padding-top: var(--titleBarHeight);
  }

  & h1,
  & h2,
  & h3,
  & h4,
  & h5,
  & h6 {
    color: var(--editorColor);
    font-weight: 500;
    line-height: 1.4;
  }

  & h4 {
    margin: 0;
    font-size: 18px;
  }

  & h5 {
    font-size: 15px;
  }

  & h6 {
    font-size: 15px;
  }

  & .notes {
    display: block;
    margin: 8px 0 0;
    font-style: italic;
    font-size: 12px;
    color: var(--editorColor80);
    /* A Windows path is one unbreakable token, so without this it widens `.pref-content`. */
    overflow-wrap: anywhere;
  }

  & .pref-content {
    position: relative;
    flex: 1;
    display: flex;
    flex-direction: column;
    max-width: calc(100vw - var(--prefSideBarWidth));
    & .title-bar {
      width: 100%;
      height: var(--titleBarHeight);
      position: fixed;
      top: 0;
      right: 0;
    }
    & .pref-setting {
      container-type: inline-size;
      padding: 50px 40px;
      padding-top: var(--titleBarHeight);
      flex: 1;
      height: calc(100vh - var(--titleBarHeight));
      overflow: auto;
    }
    & span,
    & div,
    & h1,
    & h2,
    & h3,
    & h4,
    & h5,
    & h6 {
      user-select: none;
    }
  }
  & .pref-content.frameless .pref-setting {
    /* Move the scrollbar below the titlebar */
    margin-top: var(--titleBarHeight);
    padding-top: 0;
  }
}
</style>

<style>
.is-search-target {
  animation: preference-location 1.8s ease-out;
  outline-offset: 5px;
}
@keyframes preference-location {
  from { outline: 2px solid var(--themeColor); }
  to { outline: 2px solid transparent; }
}
@media (prefers-reduced-motion: reduce) {
  .is-search-target { animation-duration: 0.1s; }
}
</style>
