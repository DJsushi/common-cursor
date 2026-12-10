import { describe, expect, it } from "vitest";
import { applyEvent, CONTROL_TIMEOUT_MS, initialState, withoutControl, withoutJoin } from "./state";
import type { Event } from "./ipc/Event";
import type { Status } from "./ipc/Status";

const status: Status = {
  device: "aa",
  name: "alice",
  platform: null,
  locked: false,
  session: { id: "s", name: "s", hosting: true, owner: true, members: [], layout: { version: 1, devices: [] }, presets: [] },
  floor_owner: null,
  paths: [],
  permissions: [],
};
const base = { ...initialState(), status };

describe("applyEvent", () => {
  it("replaces the status without keeping the tag", () => {
    const e: Event = { type: "StatusChanged", ...status, locked: true };
    const s = applyEvent(initialState(), e, 0);
    expect(s.status?.locked).toBe(true);
    expect(s.status).not.toHaveProperty("type");
  });

  it("updates members and layout inside the session, and ignores them without one", () => {
    const m: Event = { type: "MembersChanged", members: [{ device: "bb", name: "bob", color: [1, 2, 3], online: true }] };
    expect(applyEvent(base, m, 0).status?.session?.members).toHaveLength(1);
    expect(applyEvent(initialState(), m, 0)).toEqual(initialState());
    const l: Event = { type: "LayoutChanged", layout: { version: 7, devices: [] } };
    expect(applyEvent(base, l, 0).status?.session?.layout.version).toBe(7);
  });

  it("keeps one join request per id", () => {
    const e: Event = { type: "JoinRequest", id: 1, device: "bb", name: "bob", color: [0, 0, 0], monitors: [] };
    const s = applyEvent(applyEvent(base, e, 0), { ...e, name: "bobby" }, 0);
    expect(s.joinRequests.map((r) => r.name)).toEqual(["bobby"]);
    expect(withoutJoin(s, 1).joinRequests).toEqual([]);
  });

  it("gives a control prompt a deadline", () => {
    const e: Event = { type: "ControlRequest", request: 4, device: "bb", name: "bob" };
    const s = applyEvent(base, e, 1000);
    expect(s.controlRequests[0]?.deadline).toBe(1000 + CONTROL_TIMEOUT_MS);
    expect(withoutControl(s, 4).controlRequests).toEqual([]);
  });

  it("tracks the floor owner only for this device, and paths per peer", () => {
    const mine: Event = { type: "FloorChanged", receiver: "aa", owner: "bb" };
    expect(applyEvent(base, mine, 0).status?.floor_owner).toBe("bb");
    const peer: Event = { type: "FloorChanged", receiver: "cc", owner: "aa" };
    expect(applyEvent(base, peer, 0).status?.floor_owner).toBeNull();
    const p1: Event = { type: "PathChanged", peer: "bb", relay: true, rtt_ms: 50 };
    const p2: Event = { type: "PathChanged", peer: "bb", relay: false, rtt_ms: 2 };
    expect(applyEvent(applyEvent(base, p1, 0), p2, 0).status?.paths).toEqual([{ peer: "bb", relay: false, rtt_ms: 2 }]);
  });
});
