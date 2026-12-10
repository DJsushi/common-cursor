<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import Prompts from "./components/Prompts.vue";
import HomeView from "./views/HomeView.vue";
import HostView from "./views/HostView.vue";
import LayoutView from "./views/LayoutView.vue";
import PermissionsView from "./views/PermissionsView.vue";
import SessionsView from "./views/SessionsView.vue";
import { error, start, state } from "./store";

const tabs = {
  Home: HomeView,
  Sessions: SessionsView,
  Host: HostView,
  Layout: LayoutView,
  Permissions: PermissionsView,
} as const;
type Tab = keyof typeof tabs;
const tab = ref<Tab>("Home");
const view = computed(() => tabs[tab.value]);

onMounted(start);
</script>

<template>
  <div class="shell">
    <nav>
      <strong class="brand">common-cursor</strong>
      <button v-for="(_, name) in tabs" :key="name" :class="{ active: tab === name }" @click="tab = name">
        {{ name }}
      </button>
      <span class="grow" />
      <span class="muted status"><span class="dot" :class="{ on: state.connected }" /> {{ state.connected ? "Daemon running" : "Daemon unreachable" }}</span>
    </nav>
    <main>
      <p v-if="error" class="alert bad" role="alert" @click="error = null">{{ error }}</p>
      <Prompts />
      <component :is="view" />
    </main>
  </div>
</template>

<style scoped>
.shell { display: grid; grid-template-columns: 190px 1fr; min-height: 100vh; }
nav { display: flex; flex-direction: column; gap: 4px; padding: 16px 12px; background: var(--panel); border-right: 1px solid var(--line); position: sticky; top: 0; height: 100vh; }
.brand { padding: 0 8px 14px; font-size: 15px; letter-spacing: -0.01em; }
nav button { text-align: left; border-color: transparent; background: transparent; }
nav button.active { background: color-mix(in srgb, var(--accent) 14%, var(--panel)); border-color: transparent; color: var(--accent); }
.status { padding: 0 8px; font-size: 13px; }
main { padding: 24px 28px; max-width: 920px; }
@media (max-width: 640px) {
  .shell { grid-template-columns: 1fr; }
  nav { flex-direction: row; flex-wrap: wrap; height: auto; position: static; border-right: 0; border-bottom: 1px solid var(--line); }
  .brand { padding: 0 8px 0 0; }
}
</style>
