<script setup lang="ts">
import { computed, reactive, ref } from "vue";
import { send, snap } from "../api";
import { canvasMonitors, scaleOf, viewBox } from "../canvas";
import type { DeviceId } from "../ipc/DeviceId";
import type { Point } from "../ipc/Point";
import { cssColor } from "../state";
import { error, refresh, run, state } from "../store";

/** Snap distance in screen pixels; converted to canvas pixels with the current scale. */
const SNAP_PX = 24;

const svg = ref<SVGSVGElement | null>(null);
const layout = computed(() => state.status?.session?.layout ?? null);
const members = computed(() => state.status?.session?.members ?? []);
const memberOf = (id: DeviceId) => members.value.find((m) => m.device === id);
const presets = computed(() => state.status?.session?.presets ?? []);
const presetName = ref("");
const savePreset = () =>
  run(async () => {
    await send({ type: "SavePreset", name: presetName.value.trim() });
    presetName.value = "";
  });

/** Origins shown while a drag is in progress or its move is being sent. */
const shown = reactive<Record<DeviceId, Point>>({});
const originOf = (id: DeviceId, own: Point) => shown[id] ?? own;

/** The view box ignores `shown`, so it stays still while a device is dragged. */
const box = computed(() => viewBox(layout.value?.devices.flatMap((d) => canvasMonitors(d)) ?? []));
const viewAttr = computed(() => `${box.value.x} ${box.value.y} ${box.value.w} ${box.value.h}`);
const fontSize = computed(() => box.value.w / 60);

interface Drag { device: DeviceId; startX: number; startY: number; origin: Point; scale: number; latest: Point }
let drag: Drag | null = null;

function down(e: PointerEvent, device: DeviceId, origin: Point): void {
  const el = svg.value;
  if (!el || !layout.value) return;
  const r = el.getBoundingClientRect();
  (e.currentTarget as Element).setPointerCapture(e.pointerId);
  drag = { device, startX: e.clientX, startY: e.clientY, origin, scale: scaleOf(box.value, r.width, r.height), latest: origin };
}

/** Pointer position to the dragged origin, snapped through cc-core. */
async function target(d: Drag, e: PointerEvent): Promise<Point> {
  const raw = { x: d.origin.x + (e.clientX - d.startX) / d.scale, y: d.origin.y + (e.clientY - d.startY) / d.scale };
  return layout.value ? snap(layout.value, d.device, raw, SNAP_PX / d.scale) : raw;
}

async function move(e: PointerEvent): Promise<void> {
  const d = drag;
  if (!d) return;
  const p = await target(d, e);
  if (drag === d) shown[d.device] = d.latest = p;
}

function cancel(): void {
  if (drag) delete shown[drag.device];
  drag = null;
}

async function up(e: PointerEvent): Promise<void> {
  const d = drag;
  drag = null;
  if (!d) return;
  if (e.clientX === d.startX && e.clientY === d.startY) {
    delete shown[d.device]; // a plain click moves nothing
    return;
  }
  const origin = await target(d, e);
  shown[d.device] = origin;
  // The daemon validates; on a refusal (overlap, stale layout) reload what it really has.
  await run(() => send({ type: "MoveDevice", device: d.device, origin }));
  if (error.value) await run(refresh);
  delete shown[d.device];
}
</script>

<template>
  <section class="card">
    <h2>Layout</h2>
    <p v-if="!layout" class="muted">Join or host a session to arrange its screens.</p>
    <template v-else>
      <p class="muted">Drag a device next to another one. Edges snap together; greyed devices are offline.</p>
      <svg ref="svg" class="canvas" :viewBox="viewAttr" @pointermove="move" @pointerup="up" @pointercancel="cancel">
        <g v-for="d in layout.devices" :key="d.device" :class="{ off: !memberOf(d.device)?.online }"
           :style="{ '--c': memberOf(d.device) ? cssColor(memberOf(d.device)!.color) : 'var(--muted)' }"
           @pointerdown="down($event, d.device, d.origin)">
          <rect v-for="(m, i) in canvasMonitors(d, originOf(d.device, d.origin))" :key="i"
                :x="m.x" :y="m.y" :width="m.w" :height="m.h" class="monitor" :stroke-width="fontSize / 3" />
          <text v-if="d.monitors.length" :font-size="fontSize"
                :x="canvasMonitors(d, originOf(d.device, d.origin))[0]!.x + fontSize"
                :y="canvasMonitors(d, originOf(d.device, d.origin))[0]!.y + fontSize * 2">
            {{ memberOf(d.device)?.name ?? d.device.slice(0, 8) }}
          </text>
        </g>
      </svg>
      <p v-if="layout.devices.some((d) => !d.monitors.length)" class="muted">
        Some devices have not reported their screens yet.
      </p>
      <h3>Presets</h3>
      <p v-if="!presets.length" class="muted">Save this arrangement to switch back to it later.</p>
      <div v-for="p in presets" :key="p" class="row spread preset">
        <span>{{ p }}</span>
        <span class="row">
          <button @click="run(() => send({ type: 'ApplyPreset', name: p }))">Apply</button>
          <button class="danger" @click="run(() => send({ type: 'DeletePreset', name: p }))">Delete</button>
        </span>
      </div>
      <div class="row" style="margin-top: 8px">
        <input v-model="presetName" type="text" placeholder="Preset name" />
        <button :disabled="!presetName.trim()" @click="savePreset">Save arrangement</button>
      </div>
    </template>
  </section>
</template>

<style scoped>
.canvas {
  width: 100%; height: 440px; touch-action: none; user-select: none;
  border: 1px solid var(--line); border-radius: 4px;
  background-color: var(--panel);
  background-image: radial-gradient(var(--line) 1px, transparent 1px);
  background-size: 20px 20px;
}
g { cursor: grab; }
g:active { cursor: grabbing; }
.monitor { fill: color-mix(in srgb, var(--c) 16%, var(--panel)); stroke: var(--c); }
text { fill: var(--ink); font-weight: 600; pointer-events: none; }
g.off { opacity: .45; }
g.off .monitor { stroke-dasharray: 12 8; }
.preset { padding: 4px 0; border-bottom: 1px solid var(--line); }
</style>
