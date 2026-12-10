<script setup lang="ts">
import { computed, reactive, ref } from "vue";
import { call, send } from "../api";
import { run, state } from "../store";

const form = reactive({ name: "", approval: true, tickets: true, password: "" });
const ticket = ref("");
const copied = ref(false);
const hosted = computed(() => (state.status?.session?.hosting ? state.status.session : null));

const host = () =>
  run(() =>
    send({
      type: "Host",
      name: form.name.trim(),
      policy: { approval: form.approval, tickets: form.tickets, password: form.password || null },
    }),
  );
const invite = () => run(async () => (ticket.value = (await call({ type: "Invite" }, "Ticket")).ticket));
const copy = () =>
  run(async () => {
    await navigator.clipboard.writeText(ticket.value);
    copied.value = true;
    setTimeout(() => (copied.value = false), 1500);
  });
</script>

<template>
  <section v-if="hosted" class="card">
    <h2>Hosting {{ hosted.name }}</h2>
    <div class="row">
      <button class="primary" @click="invite">Create invite ticket</button>
      <button class="danger" @click="run(() => send({ type: 'StopHosting' }))">Stop hosting</button>
    </div>
    <div v-if="ticket" class="row" style="margin-top: 10px">
      <input :value="ticket" type="text" readonly class="grow mono" />
      <button @click="copy">{{ copied ? "Copied" : "Copy" }}</button>
    </div>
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
      <button class="primary" :disabled="!form.name.trim()" @click="host">Host</button>
    </div>
  </section>
</template>
