// Canvas geometry for the layout editor (pure, unit-tested). Positions are logical pixels.
import type { DeviceScreens } from "./ipc/DeviceScreens";
import type { Point } from "./ipc/Point";
import type { Rect } from "./ipc/Rect";

/** The device's monitors in canvas coordinates, shifted to `origin` (default: its own). */
export function canvasMonitors(d: DeviceScreens, origin: Point = d.origin): Rect[] {
  return d.monitors.map((m) => ({ ...m, x: m.x + origin.x, y: m.y + origin.y }));
}

/** Smallest rect containing all `rects`; `null` when there are none. */
export function union(rects: Rect[]): Rect | null {
  const [first, ...rest] = rects;
  if (!first) return null;
  let [x0, y0, x1, y1] = [first.x, first.y, first.x + first.w, first.y + first.h];
  for (const r of rest) {
    x0 = Math.min(x0, r.x);
    y0 = Math.min(y0, r.y);
    x1 = Math.max(x1, r.x + r.w);
    y1 = Math.max(y1, r.y + r.h);
  }
  return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}

/**
 * The visible canvas area: the bounds of `rects` plus a margin of `margin` times their larger
 * side, so there is room to drag a device to any side of the others.
 */
export function viewBox(rects: Rect[], margin = 0.5): Rect {
  const b = union(rects) ?? { x: 0, y: 0, w: 1920, h: 1080 };
  const m = Math.max(b.w, b.h) * margin;
  return { x: b.x - m, y: b.y - m, w: b.w + 2 * m, h: b.h + 2 * m };
}

/**
 * Screen pixels per canvas pixel when `box` is drawn into a `width` x `height` element with
 * "meet" aspect (SVG default), the scale used to turn pointer deltas into canvas deltas.
 */
export function scaleOf(box: Rect, width: number, height: number): number {
  return Math.min(width / box.w, height / box.h);
}
