// The app's single reactive store: daemon state, actions and the bridge subscription.
import { reactive, ref } from "vue";
import { call, listenAll, send } from "./api";
import type { ControlAnswer } from "./ipc/ControlAnswer";
import type { DeviceId } from "./ipc/DeviceId";
import type { PermissionLevel } from "./ipc/PermissionLevel";
import {
  applyEvent,
  initialState,
  withoutControl,
  withoutJoin,
  type State,
} from "./state";

export const state = reactive<State>(initialState());
/** Last error to show in the banner. */
export const error = ref<string | null>(null);
/** `Date.now()`, refreshed while the window is open (drives prompt countdowns). */
export const now = ref(Date.now());

/** Permission levels set from this UI. The daemon cannot report them back (open issue). */
export const levels = reactive<Record<DeviceId, PermissionLevel>>(loadLevels());

function loadLevels(): Record<DeviceId, PermissionLevel> {
  try {
    return JSON.parse(localStorage.getItem("levels") ?? "{}");
  } catch {
    return {};
  }
}

function assign(next: State): void {
  Object.assign(state, next);
}

/** Run a UI action; show its error in the banner instead of throwing. */
export async function run(action: () => Promise<unknown>): Promise<void> {
  try {
    await action();
    error.value = null;
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e);
  }
}

/** Reload status and pending join requests from the daemon. */
export async function refresh(): Promise<void> {
  const [{ type: _s, ...status }, { requests }] = await Promise.all([
    call({ type: "Status" }, "Status"),
    call({ type: "JoinRequests" }, "JoinRequests").catch(() => ({ requests: [] })),
  ]);
  state.status = status;
  state.joinRequests = requests;
}

/** Connect to the bridge's event stream. Call once at startup. */
export async function start(): Promise<void> {
  await listenAll({
    up: () => {
      state.connected = true;
      void run(refresh);
    },
    down: () => {
      state.connected = false;
    },
    event: (e) => assign(applyEvent(state, e, Date.now())),
  });
  setInterval(() => {
    now.value = Date.now();
    for (const c of state.controlRequests) {
      if (c.deadline <= now.value) void answerControl(c.request, c.device, "deny");
    }
  }, 250);
}

export async function answerControl(request: number, device: DeviceId, answer: ControlAnswer): Promise<void> {
  assign(withoutControl(state, request));
  if (answer === "always") setLevel(device, "always", false);
  await run(() => send({ type: "AnswerControl", request, answer }));
}

export async function decideJoin(id: number, approve: boolean): Promise<void> {
  assign(withoutJoin(state, id));
  await run(() => send(approve ? { type: "ApproveJoin", id } : { type: "DenyJoin", id }));
}

export async function setLevel(device: DeviceId, level: PermissionLevel, notify = true): Promise<void> {
  levels[device] = level;
  try {
    localStorage.setItem("levels", JSON.stringify(levels));
  } catch {
    // Storage unavailable: the level is only remembered until the window reloads.
  }
  if (notify) await run(() => send({ type: "SetPermission", device, level }));
}
