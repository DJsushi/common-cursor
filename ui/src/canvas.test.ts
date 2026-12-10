import { describe, expect, it } from "vitest";
import { canvasMonitors, scaleOf, union, viewBox } from "./canvas";

describe("canvas", () => {
  it("shifts monitors by the origin", () => {
    const d = { device: "aa", origin: { x: 100, y: 50 }, monitors: [{ x: 0, y: 0, w: 10, h: 10 }] };
    expect(canvasMonitors(d)).toEqual([{ x: 100, y: 50, w: 10, h: 10 }]);
    expect(canvasMonitors(d, { x: 0, y: 0 })).toEqual(d.monitors);
  });

  it("unions rects", () => {
    expect(union([])).toBeNull();
    expect(union([{ x: 0, y: 0, w: 10, h: 10 }, { x: 20, y: -5, w: 10, h: 10 }])).toEqual({ x: 0, y: -5, w: 30, h: 15 });
  });

  it("pads the view box by a share of the larger side", () => {
    expect(viewBox([{ x: 0, y: 0, w: 100, h: 40 }], 0.5)).toEqual({ x: -50, y: -50, w: 200, h: 140 });
    expect(viewBox([]).w).toBeGreaterThan(1920);
  });

  it("scales like SVG meet", () => {
    expect(scaleOf({ x: 0, y: 0, w: 200, h: 100 }, 400, 400)).toBe(2);
    expect(scaleOf({ x: 0, y: 0, w: 100, h: 200 }, 400, 400)).toBe(2);
  });
});
