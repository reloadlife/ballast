"use client";
import { useEffect, useRef, useState } from "react";
import { categories, cleanableGb, drawing, freeGb, resting, type State, view } from "@/lib/disk-block";

const copy = (state: State): State => ({ ...state, lifts: { ...state.lifts } });

export function DiskBlock() {
  const [state, setState] = useState(resting);
  const [focused, setFocused] = useState<string | null>(null);
  const [isCleaned, setIsCleaned] = useState(false);
  const target = useRef(copy(resting));
  const current = useRef(copy(resting));
  const frame = useRef<number | null>(null);
  const drag = useRef<number | null>(null);

  useEffect(() => () => void (frame.current !== null && cancelAnimationFrame(frame.current)), []);

  /** Moves toward the target, and stops once it's there. */
  function move() {
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
      current.current = copy(target.current);
      setState(copy(current.current));
      return;
    }
    if (frame.current !== null) return;
    let last = performance.now();
    const step = (now: number) => {
      const share = 1 - Math.exp(-Math.min((now - last) / 1000, 0.05) * 9);
      last = now;
      let isMoving = false;
      const nearer = (from: number, to: number) => {
        if (Math.abs(to - from) < 0.002) return to;
        isMoving = true;
        return from + (to - from) * share;
      };
      const { yaw, away, lifts } = current.current;
      current.current = {
        yaw: nearer(yaw, target.current.yaw),
        away: nearer(away, target.current.away),
        lifts: Object.fromEntries(
          categories.map(({ id }) => [id, nearer(lifts[id] ?? 0, target.current.lifts[id] ?? 0)]),
        ),
      };
      setState(copy(current.current));
      frame.current = isMoving ? requestAnimationFrame(step) : null;
    };
    frame.current = requestAnimationFrame(step);
  }

  function focus(id: string | null) {
    if (drag.current !== null) return;
    setFocused(id);
    target.current.lifts = id ? { [id]: 1 } : {};
    move();
  }

  function clean() {
    setIsCleaned(!isCleaned);
    target.current.away = isCleaned ? 0 : 1;
    move();
  }

  const { floor, edge, under, shadows, blocks } = drawing(state);
  return (
    <div className="disk">
      <p className="disk-free" role="status">
        <strong>{isCleaned ? freeGb + cleanableGb : freeGb} GB</strong>
        <span>free on a sample disk of 494 GB</span>
      </p>
      <svg
        viewBox={`0 0 ${view.width} ${view.height}`}
        className="disk-drawing"
        role="img"
        aria-label={`A disk drawn as a deck of blocks. ${categories.map((c) => `${c.name} ${c.gb} GB`).join(", ")}, free ${freeGb} GB.`}
        onPointerDown={(event) => {
          if (event.button !== 0) return;
          drag.current = event.clientX;
          event.currentTarget.setPointerCapture(event.pointerId);
        }}
        onPointerMove={(event) => {
          if (drag.current === null) return;
          target.current.yaw -= (event.clientX - drag.current) * 0.008;
          drag.current = event.clientX;
          move();
        }}
        onPointerUp={() => (drag.current = null)}
        onPointerCancel={() => (drag.current = null)}
        onPointerLeave={() => focus(null)}
      >
        <defs>
          <filter id="disk-soft" x="-30%" y="-30%" width="160%" height="160%">
            <feGaussianBlur stdDeviation="18" />
          </filter>
          <filter id="disk-near" x="-30%" y="-30%" width="160%" height="160%">
            <feGaussianBlur stdDeviation="4" />
          </filter>
          <clipPath id="disk-floor">
            <polygon points={floor} />
          </clipPath>
        </defs>
        <polygon points={under} opacity="0.2" filter="url(#disk-soft)" />
        {edge.map((side) => (
          <g key={side.points}>
            <polygon points={side.points} fill="#f8f9f8" />
            <polygon points={side.points} opacity={side.shade} />
          </g>
        ))}
        <polygon points={floor} fill="#f8f9f8" stroke="#21383a29" />
        <g clipPath="url(#disk-floor)">
          <g filter="url(#disk-near)">
            {shadows.map((shadow, i) => (
              <polygon key={i} points={shadow.points} opacity={0.2 * shadow.opacity} />
            ))}
          </g>
        </g>
        {blocks.map(({ category, sides, top, opacity }) => (
          <g
            key={category.id}
            opacity={opacity}
            onPointerEnter={() => focus(category.id)}
            pointerEvents={opacity < 0.5 ? "none" : undefined}
          >
            {sides.map((side, i) => (
              <g key={i}>
                <polygon points={side.points} fill={category.color} />
                <polygon points={side.points} opacity={side.shade} />
              </g>
            ))}
            <polygon points={top} fill={category.color} stroke="#ffffff4d" strokeWidth="0.75" />
          </g>
        ))}
      </svg>
      <ul className="disk-list">
        {categories.map(({ id, name, gb, color, cleanable }) => (
          <li
            key={id}
            className={`${focused === id ? "is-focused" : ""} ${isCleaned && cleanable ? "is-gone" : ""}`}
            onPointerEnter={() => focus(id)}
            onPointerLeave={() => focus(null)}
          >
            <i style={{ background: color }} />
            {name}
            <span>{gb} GB</span>
          </li>
        ))}
      </ul>
      <button type="button" className="disk-clean" onClick={clean}>
        {isCleaned ? "Put them back" : "Lift off caches and build files"}
      </button>
    </div>
  );
}
