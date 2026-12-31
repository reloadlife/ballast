/**
 * The disk as the apps draw it: a deck the size of the whole disk, with a
 * block for everything it holds. Every block is equally tall, so the area it
 * covers is its true share, and bare deck is free space. The same geometry as
 * Sources/Ballast/Views/Design/DiskBlock.swift.
 */
export type Category = {
  id: string;
  name: string;
  gb: number;
  color: string;
  /** What cleaning can take off the disk. */
  cleanable?: boolean;
};

/** Sample figures, the ones in the picture of the Mac app. */
export const categories: Category[] = [
  { id: "apps", name: "Applications", gb: 62, color: "#182b2d" },
  { id: "files", name: "Your files", gb: 190, color: "#415a5b" },
  { id: "caches", name: "Caches", gb: 31, color: "#f4602a", cleanable: true },
  { id: "build", name: "Build files", gb: 39, color: "#f9a886", cleanable: true },
  { id: "system", name: "System Data", gb: 87, color: "#bfc4c0" },
  { id: "trash", name: "In Trash", gb: 12, color: "#556463" },
];
export const freeGb = 73;
export const cleanableGb = categories.reduce((sum, c) => sum + (c.cleanable ? c.gb : 0), 0);

export const restingYaw = -0.62;
export const view = { width: 640, height: 500 };

type Rect = { x: number; y: number; w: number; h: number };
type Point = [number, number];
export type Face = { points: string; shade: number };
export type Drawn = { category: Category; sides: Face[]; top: string; opacity: number };

const deck: Rect = { x: 0, y: 0, w: 1.3, h: 1 };
const height = 0.3;
const pitch = 0.62;
const gap = 0.011;
const scale = Math.min(view.width / 1.78, view.height / 1.42);

/** Squarified: rows of blocks, each as close to square as they get. */
function squarify(values: number[], within: Rect): Rect[] {
  const total = values.reduce((a, b) => a + b, 0);
  const areas = values.map((v) => (v / total) * within.w * within.h);
  const placed: Rect[] = [];
  let rest = { ...within };
  let start = 0;
  while (start < areas.length) {
    const side = Math.min(rest.w, rest.h);
    const worst = (end: number) => {
      const row = areas.slice(start, end);
      const sum = row.reduce((a, b) => a + b, 0);
      return Math.max(...row.map((a) => Math.max((side * side * a) / (sum * sum), (sum * sum) / (side * side * a))));
    };
    let end = start + 1;
    while (end < areas.length && worst(end + 1) <= worst(end)) end++;
    const row = areas.slice(start, end);
    const thick = row.reduce((a, b) => a + b, 0) / side;
    let along = 0;
    for (const area of row) {
      const long = area / thick;
      placed.push(
        rest.w >= rest.h
          ? { x: rest.x, y: rest.y + along, w: thick, h: long }
          : { x: rest.x + along, y: rest.y, w: long, h: thick },
      );
      along += long;
    }
    rest =
      rest.w >= rest.h
        ? { x: rest.x + thick, y: rest.y, w: rest.w - thick, h: rest.h }
        : { x: rest.x, y: rest.y + thick, w: rest.w, h: rest.h - thick };
    start = end;
  }
  return placed;
}

// Biggest first; the Trash and the free deck always come last.
const ordered = [
  ...categories.filter((c) => c.id !== "trash").sort((a, b) => b.gb - a.gb),
  ...categories.filter((c) => c.id === "trash"),
];
const rects = squarify([...ordered.map((c) => c.gb), freeGb], deck);

function project([x, y]: Point, z: number, yaw: number): string {
  const dx = x - deck.w / 2;
  const dy = y - deck.h / 2;
  const side = dx * Math.cos(yaw) - dy * Math.sin(yaw);
  const depth = dx * Math.sin(yaw) + dy * Math.cos(yaw);
  const near = 1 / (1 - 0.13 * depth);
  const px = view.width / 2 + side * near * scale;
  const py = view.height * 0.56 + (depth * Math.sin(pitch) - z * Math.cos(pitch)) * near * scale;
  // Rounded, so the server's drawing and the browser's are the same text.
  return `${px.toFixed(1)},${py.toFixed(1)}`;
}

const corners = (r: Rect): Point[] => [
  [r.x, r.y],
  [r.x + r.w, r.y],
  [r.x + r.w, r.y + r.h],
  [r.x, r.y + r.h],
];
const inset = (r: Rect, by: number): Rect => ({ x: r.x + by, y: r.y + by, w: r.w - 2 * by, h: r.h - 2 * by });
const face = (r: Rect, z: number, yaw: number) => corners(r).map((c) => project(c, z, yaw)).join(" ");

/** The sides facing the camera. The light stands to its left, wherever it turns. */
function sides(r: Rect, base: number, top: number, yaw: number, shade: (light: number) => number): Face[] {
  const points = corners(r);
  const normals: Point[] = [[0, -1], [1, 0], [0, 1], [-1, 0]];
  return normals.flatMap(([nx, ny], i) => {
    if (nx * Math.sin(yaw) + ny * Math.cos(yaw) <= 0.02) return [];
    const a = points[i];
    const b = points[(i + 1) % 4];
    const light = 0.5 - 0.5 * (nx * Math.cos(yaw) - ny * Math.sin(yaw));
    return {
      points: [project(a, top, yaw), project(b, top, yaw), project(b, base, yaw), project(a, base, yaw)].join(" "),
      shade: Number(shade(light).toFixed(3)),
    };
  });
}

/** Whether `a` can hide part of `b`: it's on the camera's side of a line between them. */
function canCover(a: Rect, b: Rect, yaw: number): boolean {
  const e = 1e-6;
  const s = Math.sin(yaw);
  const c = Math.cos(yaw);
  const right = a.x >= b.x + b.w - e;
  const left = a.x + a.w <= b.x + e;
  const below = a.y >= b.y + b.h - e;
  const above = a.y + a.h <= b.y + e;
  const nearer = (right && s > 0) || (left && s < 0) || (below && c > 0) || (above && c < 0);
  const farther = (right && s < 0) || (left && s > 0) || (below && c < 0) || (above && c > 0);
  return nearer && !farther;
}

export type State = {
  yaw: number;
  /** What can be cleaned, 0 (in place) to 1 (gone). */
  away: number;
  /** How far each category is raised, 0 to 1. */
  lifts: Record<string, number>;
};
export const resting: State = { yaw: restingYaw, away: 0, lifts: {} };

export function drawing({ yaw, away, lifts }: State) {
  let rest = ordered.map((category, i) => ({ category, rect: rects[i] }));
  const farthestFirst: typeof rest = [];
  while (rest.length) {
    const next = rest.find((a) => rest.every((b) => a === b || !canCover(a.rect, b.rect, yaw))) ?? rest[0];
    farthestFirst.push(next);
    rest = rest.filter((r) => r !== next);
  }
  const wide = inset(deck, -0.03);
  const shadows: { points: string; opacity: number }[] = [];
  const blocks = farthestFirst.map(({ category, rect }): Drawn => {
    const leaving = category.cleanable ? away : 0;
    const base = (lifts[category.id] ?? 0) * 0.11 + (category.cleanable ? 0.035 : 0) + leaving * 0.55;
    const own = inset(rect, Math.min(gap, rect.w / 3, rect.h / 3));
    const reach = 0.05 + base * 0.9;
    const shadow = {
      ...own,
      x: own.x + reach * (Math.cos(yaw) + Math.sin(yaw)),
      y: own.y + reach * (Math.cos(yaw) - Math.sin(yaw)),
    };
    const opacity = Number((1 - leaving).toFixed(3));
    shadows.push({ points: face(shadow, 0, yaw), opacity });
    return {
      category,
      sides: sides(own, base, base + height, yaw, (light) => 0.46 - 0.3 * light),
      top: face(own, base + height, yaw),
      opacity,
    };
  });
  return {
    floor: face(wide, 0, yaw),
    edge: sides(wide, -0.045, 0, yaw, (light) => 0.34 - 0.18 * light),
    under: face(wide, -0.16, yaw),
    shadows,
    blocks,
  };
}
