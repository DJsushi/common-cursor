<script setup lang="ts">
import { computed } from "vue";
import { send } from "../api";
import { cssColor, shortId } from "../state";
import { run, state } from "../store";

const status = computed(() => state.status);
const session = computed(() => status.value?.session ?? null);
const pathOf = (id: string) => status.value?.paths.find((p) => p.peer === id);
const nameOf = (id: string) => session.value?.members.find((m) => m.device === id)?.name ?? shortId(id);
</script>

<template>
  <p v-if="!status" class="muted">Waiting for the daemon to answer.</p>
  <template v-else>
    <section class="card">
      <div class="row spread">
        <div>
          <h2>{{ status.name }}</h2>
          <div class="row muted">
            <span class="mono">{{ shortId(status.device) }}</span>
            <span>{{ status.platform ?? "No input backend found" }}</span>
          </div>
        </div>
        <label class="check">
          <input
            type="checkbox"
            :checked="status.locked"
            @change="run(() => send({ type: 'Lock', locked: ($event.target as HTMLInputElement).checked }))"
          />
          Lock: nobody can control this PC
        </label>
      </div>
      <p v-if="status.floor_owner">
        <strong>{{ nameOf(status.floor_owner) }}</strong> is driving this PC.
      </p>
    </section>

    <section class="card">
      <h2>Session</h2>
      <p v-if="!session" class="muted">You are not in a session. Join one under Sessions or start one under Host.</p>
      <template v-else>
        <div class="row spread">
          <div class="row">
            <strong>{{ session.name }}</strong>
            <span class="muted">{{ session.hosting ? "You host this session" : session.owner ? "You own this session" : "You are a member" }}</span>
          </div>
          <button v-if="session.hosting" class="danger" @click="run(() => send({ type: 'StopHosting' }))">Stop hosting</button>
          <button v-else class="danger" @click="run(() => send({ type: 'LeaveSession' }))">Leave session</button>
        </div>
        <table>
          <thead><tr><th>Member</th><th>Path</th><th>Round trip</th></tr></thead>
          <tbody>
            <tr v-for="m in session.members" :key="m.device">
              <td>
                <span class="row">
                  <span class="swatch" :class="{ off: !m.online }" :style="{ '--c': cssColor(m.color) }" />
                  {{ m.name }}
                  <span v-if="m.device === status.device" class="muted">this device</span>
                  <span v-if="!m.online" class="muted">offline</span>
                </span>
              </td>
              <td>{{ pathOf(m.device) ? (pathOf(m.device)?.relay ? "Relay" : "Direct") : "" }}</td>
              <td class="num">{{ pathOf(m.device)?.rtt_ms != null ? pathOf(m.device)?.rtt_ms + " ms" : "" }}</td>
            </tr>
          </tbody>
        </table>
      </template>
    </section>
  </template>
</template>
