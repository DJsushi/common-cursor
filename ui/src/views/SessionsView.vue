<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import { call, send } from "../api";
import type { LanSession } from "../ipc/LanSession";
import type { JoinTarget } from "../ipc/JoinTarget";
import { shortId } from "../state";
import { run } from "../store";

const found = ref<LanSession[]>([]);
const ticket = ref("");
const password = ref("");

const load = () => run(async () => (found.value = (await call({ type: "Sessions" }, "Sessions")).sessions));
const join = (target: JoinTarget) =>
  run(() => send({ type: "Join", target, password: password.value || null }));

let timer: number | undefined;
onMounted(() => {
  void load();
  timer = window.setInterval(load, 3000);
});
onUnmounted(() => clearInterval(timer));
</script>

<template>
  <section class="card">
    <div class="row spread">
      <h2>On this network</h2>
      <button @click="load">Refresh</button>
    </div>
    <p v-if="!found.length" class="muted">No sessions found yet.</p>
    <table v-else>
      <tbody>
        <tr v-for="s in found" :key="s.session">
          <td>{{ s.name }}</td>
          <td class="muted mono">{{ shortId(s.host) }}</td>
          <td><button class="primary" @click="join({ type: 'Lan', host: s.host })">Join</button></td>
        </tr>
      </tbody>
    </table>
  </section>
  <section class="card">
    <h2>Join</h2>
    <div class="row">
      <input v-model="ticket" type="text" placeholder="Invite ticket (cc1...)" class="grow" />
      <button class="primary" :disabled="!ticket.trim()" @click="join({ type: 'Ticket', ticket: ticket.trim() })">
        Join with ticket
      </button>
    </div>
    <div class="row" style="margin-top: 8px">
      <input v-model="password" type="password" placeholder="Password, if the session has one" />
      <span class="muted">Used by every Join button on this page.</span>
    </div>
  </section>
</template>
