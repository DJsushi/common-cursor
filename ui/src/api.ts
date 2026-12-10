// Thin typed wrapper over the Rust bridge (src-tauri/src/bridge.rs).
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { DeviceId } from "./ipc/DeviceId";
import type { Event } from "./ipc/Event";
import type { Layout } from "./ipc/Layout";
import type { Point } from "./ipc/Point";
import type { RequestBody } from "./ipc/RequestBody";
import type { ResponseBody } from "./ipc/ResponseBody";

type Body<T extends ResponseBody["type"]> = Extract<ResponseBody, { type: T }>;

/** Send a request; throws the daemon's error message, or if the answer is not a `type`. */
export async function call<T extends ResponseBody["type"]>(
  body: RequestBody,
  type: T,
): Promise<Body<T>> {
  const res = await invoke<ResponseBody>("request", { body });
  if (res.type === "Error") throw new Error(res.message);
  if (res.type !== type) throw new Error(`unexpected response ${res.type}`);
  return res as Body<T>;
}

/** Send a request whose answer is just `Ok`. */
export async function send(body: RequestBody): Promise<void> {
  await call(body, "Ok");
}

/** `Layout::snap` from cc-core: nudge `origin` onto a neighbour's edge within `radius` px. */
export function snap(layout: Layout, device: DeviceId, origin: Point, radius: number): Promise<Point> {
  return invoke<Point>("snap", { layout, device, origin, radius });
}

/** Subscribe to bridge events; returns the unsubscribe function. */
export async function listenAll(handlers: {
  up: () => void;
  down: () => void;
  event: (e: Event) => void;
}): Promise<() => void> {
  const offs = await Promise.all([
    listen("daemon-up", handlers.up),
    listen("daemon-down", handlers.down),
    listen<Event>("daemon-event", (e) => handlers.event(e.payload)),
  ]);
  return () => offs.forEach((off) => off());
}
