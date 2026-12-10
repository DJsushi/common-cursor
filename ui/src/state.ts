// Pure UI state and the reducer that applies daemon events to it (unit-tested).
import type { DeviceId } from "./ipc/DeviceId";
import type { Event } from "./ipc/Event";
import type { JoinRequest } from "./ipc/JoinRequest";
import type { Status } from "./ipc/Status";

/** How long a control prompt is shown before it counts as denied. */
export const CONTROL_TIMEOUT_MS = 15_000;

/** A remote device asking to control this PC. */
export interface ControlPrompt {
  request: number;
  device: DeviceId;
  name: string;
  /** `Date.now()` at which the prompt expires. */
  deadline: number;
}

export interface State {
  connected: boolean;
  status: Status | null;
  joinRequests: JoinRequest[];
  controlRequests: ControlPrompt[];
}

export function initialState(): State {
  return { connected: false, status: null, joinRequests: [], controlRequests: [] };
}

/** First 8 hex digits of a device id, for display. */
export function shortId(id: DeviceId): string {
  return id.slice(0, 8);
}

/** Apply one daemon event; returns a new state. `now` is `Date.now()`. */
export function applyEvent(s: State, e: Event, now: number): State {
  const st = s.status;
  switch (e.type) {
    case "StatusChanged": {
      const { type: _type, ...status } = e;
      return { ...s, status };
    }
    case "MembersChanged":
      return st?.session ? { ...s, status: { ...st, session: { ...st.session, members: e.members } } } : s;
    case "LayoutChanged":
      return st?.session ? { ...s, status: { ...st, session: { ...st.session, layout: e.layout } } } : s;
    case "JoinRequest": {
      const { type: _type, ...req } = e;
      return { ...s, joinRequests: [...s.joinRequests.filter((r) => r.id !== req.id), req] };
    }
    case "ControlRequest":
      return {
        ...s,
        controlRequests: [
          ...s.controlRequests.filter((c) => c.request !== e.request),
          { request: e.request, device: e.device, name: e.name, deadline: now + CONTROL_TIMEOUT_MS },
        ],
      };
    case "FloorChanged":
      // Only our own floor is shown; a peer as `receiver` is a device we send to.
      return st && e.receiver === st.device ? { ...s, status: { ...st, floor_owner: e.owner } } : s;
    case "PathChanged": {
      const { type: _type, ...path } = e;
      return st ? { ...s, status: { ...st, paths: [...st.paths.filter((p) => p.peer !== path.peer), path] } } : s;
    }
  }
}

/** Drop a join request that was answered. */
export function withoutJoin(s: State, id: number): State {
  return { ...s, joinRequests: s.joinRequests.filter((r) => r.id !== id) };
}

/** Drop a control prompt that was answered or expired. */
export function withoutControl(s: State, request: number): State {
  return { ...s, controlRequests: s.controlRequests.filter((c) => c.request !== request) };
}

/** A member's cursor color as a CSS value. */
export function cssColor(c: [number, number, number]): string {
  return `rgb(${c[0]} ${c[1]} ${c[2]})`;
}
