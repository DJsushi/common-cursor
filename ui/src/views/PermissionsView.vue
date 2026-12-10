<script setup lang="ts">
import { computed } from "vue";
import type { PermissionLevel } from "../ipc/PermissionLevel";
import { cssColor } from "../state";
import { levels, setLevel, state } from "../store";

const options: PermissionLevel[] = ["always", "ask", "never"];
const others = computed(() => state.status?.session?.members.filter((m) => m.device !== state.status?.device) ?? []);
</script>

<template>
  <section class="card">
    <h2>Who may control this PC</h2>
    <p v-if="!others.length" class="muted">No other devices in the session.</p>
    <table v-else>
      <tbody>
        <tr v-for="m in others" :key="m.device">
          <td><span class="row"><span class="swatch" :class="{ off: !m.online }" :style="{ '--c': cssColor(m.color) }" />{{ m.name }}</span></td>
          <td> </td>
          <td class="row">
            <button
              v-for="o in options"
              :key="o"
              :class="{ active: levels[m.device] === o }"
              @click="setLevel(m.device, o)"
            >
              {{ o }}
            </button>
          </td>
        </tr>
      </tbody>
    </table>
    <p class="muted">The highlighted level is the last one you set here. Devices you have not set ask first.</p>
  </section>
</template>
