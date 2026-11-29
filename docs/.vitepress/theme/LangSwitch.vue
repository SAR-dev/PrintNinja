<script setup lang="ts">
import { useData } from "vitepress";

defineProps<{ screen?: boolean }>();

// `lang` is the locale key set in the VitePress config (root: en, ja: ja).
const { lang } = useData();
</script>

<template>
  <div
    class="pn-langs"
    :class="{ 'pn-langs-screen': screen }"
    role="group"
    aria-label="Language / 言語"
  >
    <a
      href="/docs/"
      :class="{ active: lang === 'en' }"
      :aria-current="lang === 'en' ? 'page' : undefined"
      >EN</a
    >
    <a
      href="/docs/ja/"
      :class="{ active: lang === 'ja' }"
      :aria-current="lang === 'ja' ? 'page' : undefined"
      >日本語</a
    >
  </div>
</template>
