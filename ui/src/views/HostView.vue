<script setup lang="ts">
import { computed, reactive, ref } from "vue";
import { call, send } from "../api";
import type { HostPolicy } from "../ipc/HostPolicy";
import { run, state } from "../store";

const form = reactive({ name: "", approval: true, tickets: true, password: "", server: "" });
const ticket = ref("");
const copied = ref(false);
/** The session we may invite to: hosted here, or owned on a server. */
const owned = computed(() => {
  const s = state.status?.session;
  return s && (s.hosting || s.owner) ? s : null;
});

const policy = (): HostPolicy => ({ approval: form.approval, tickets: form.tickets, password: form.password || null });
const host = () => run(() => send({ type: "Host", name: form.name.trim(), policy: policy() }));
const create = () =>
  run(() => send({ type: "CreateOnServer", server: form.server.trim(), name: form.name.trim(), policy: policy() }));
const invite = () => run(async () => (ticket.value = (await call({ type: "Invite" }, "Ticket")).ticket));
const copy = () =>
  run(async () => {
    await navigator.clipboard.writeText(ticket.value);
    copied.value = true;
    setTimeout(() => (copied.value = false), 1500);
  });
</script>

<template>
  <section v-if="owned" class="card">
    <h2>{{ owned.hosting ? "Hosting" : "You own" }} {{ owned.name }}</h2>
    <div class="row">
      <button class="primary" @click="invite">Create invite ticket</button>
      <button v-if="owned.hosting" class="danger" @click="run(() => send({ type: 'StopHosting' }))">Stop hosting</button>
    </div>
    <div v-if="ticket" class="row" style="margin-top: 10px">
      <input :value="ticket" type="text" readonly class="grow mono" />
      <button @click="copy">{{ copied ? "Copied" : "Copy" }}</button>
    </div>
  </section>
  <section v-else-if="state.status?.session" class="card">
    <h2>Host a session</h2>
    <p class="muted">Leave the current session to host or create one.</p>
  </section>
  <section v-else class="card">
    <h2>Host a session</h2>
    <div class="row">
      <input v-model="form.name" type="text" placeholder="Session name" />
    </div>
    <h3>Who may join</h3>
    <label class="check"><input v-model="form.approval" type="checkbox" /> Unknown devices wait for my approval</label>
    <label class="check"><input v-model="form.tickets" type="checkbox" /> Invite tickets</label>
    <div class="row" style="margin-top: 8px">
      <input v-model="form.password" type="password" placeholder="Password (optional)" />
    </div>
    <div class="row" style="margin-top: 12px">
      <button class="primary" :disabled="!form.name.trim()" @click="host">Host on this PC</button>
    </div>
    <h3>Or on a server</h3>
    <p class="muted">Paste the ticket a common-cursor-server printed at startup. The session stays up when this PC is off.</p>
    <div class="row">
      <input v-model="form.server" type="text" placeholder="Server ticket (endpoint…)" class="grow mono" />
      <button :disabled="!form.name.trim() || !form.server.trim()" @click="create">Create on server</button>
    </div>
  </section>
</template>
