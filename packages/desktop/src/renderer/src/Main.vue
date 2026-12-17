<script setup lang="ts">
import { elementPlusLocale } from '@/i18n'
</script>

<template>
  <el-config-provider :locale="elementPlusLocale">
    <div id="app">
      <router-view />
    </div>
  </el-config-provider>
</template>
