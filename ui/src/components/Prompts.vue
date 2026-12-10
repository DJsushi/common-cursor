<script setup lang="ts">
import { answerControl, decideJoin, now, state } from "../store";
import { shortId } from "../state";
</script>

<template>
  <div v-for="r in state.joinRequests" :key="'j' + r.id" class="alert" role="alert">
    <div class="grow">
      <strong>{{ r.name }}</strong> <span class="muted mono">{{ shortId(r.device) }}</span> wants to join this session.
    </div>
    <button class="primary" @click="decideJoin(r.id, true)">Approve</button>
    <button class="danger" @click="decideJoin(r.id, false)">Deny</button>
  </div>
  <div v-for="c in state.controlRequests" :key="'c' + c.request" class="alert" role="alert">
    <div class="grow">
      <strong>{{ c.name }}</strong> <span class="muted mono">{{ shortId(c.device) }}</span> wants to control this PC.
      <span class="muted num">Denied in {{ Math.max(0, Math.ceil((c.deadline - now) / 1000)) }} s.</span>
    </div>
    <button class="primary" @click="answerControl(c.request, c.device, 'allow-once')">Allow once</button>
    <button @click="answerControl(c.request, c.device, 'always')">Always allow</button>
    <button class="danger" @click="answerControl(c.request, c.device, 'deny')">Deny</button>
  </div>
</template>
