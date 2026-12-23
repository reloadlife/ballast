"use client";
import { useEffect, useRef, useState } from "react";
import {
  IconActivity,
  IconArrowUpRight,
  IconRotateClockwise,
  IconStack2,
} from "@tabler/icons-react";
import { asset } from "@/lib/site";
import type { SculptureMode, createStorageScene } from "./storage-scene";

type Scene = ReturnType<typeof createStorageScene>;

export function StorageSculpture() {
  const host = useRef<HTMLDivElement>(null);
  const scene = useRef<Scene | null>(null);
  const mounted = useRef(false);
  const initializing = useRef(false);
  const dragging = useRef<{ x: number; y: number } | null>(null);

  const [hydrated, setHydrated] = useState(false);
  const [ready, setReady] = useState(false);
  const [mode, setMode] = useState<SculptureMode>("packed");
  const [loading, setLoading] = useState(false);
  const [failed, setFailed] = useState(false);

  const reduce = () =>
    typeof window !== "undefined" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  async function activate(initialMode: SculptureMode = mode) {
    if (initializing.current || scene.current || failed) return;
    initializing.current = true;
    setLoading(true);
    try {
      const { createStorageScene } = await import("./storage-scene");
      if (!mounted.current || !host.current) return;
      const instance = createStorageScene(host.current);
      instance.setReducedMotion(reduce());
      instance.setMode(initialMode);
      scene.current = instance;
      setReady(true);
    } catch {
      if (mounted.current) setFailed(true);
    } finally {
      if (mounted.current) setLoading(false);
      initializing.current = false;
    }
  }

  useEffect(() => {
    mounted.current = true;
    setHydrated(true);

    const media = window.matchMedia("(prefers-reduced-motion: reduce)");
    const onChange = () => scene.current?.setReducedMotion(media.matches);
    media.addEventListener("change", onChange);

    // Auto-mount 3D studio scene as soon as hero is visible (even on mobile/touch)
    let observer: IntersectionObserver | null = null;
    if (host.current) {
      observer = new IntersectionObserver(
        (entries) => {
          if (entries.some((e) => e.isIntersecting)) {
            void activate("packed");
            observer?.disconnect();
          }
        },
        { threshold: 0.05 },
      );
      observer.observe(host.current);
    }

    return () => {
      mounted.current = false;
      observer?.disconnect();
      media.removeEventListener("change", onChange);
      scene.current?.dispose();
      scene.current = null;
    };
  }, []);

  function selectMode(next: SculptureMode) {
    setMode(next);
    if (!scene.current) {
      void activate(next);
    } else {
      scene.current.setMode(next);
    }
  }

  const isOpen = mode === "open";

  return (
    <div className={`sculpture ${isOpen ? "is-open" : ""} mode-${mode}`}>
      <div
        className="sculpture-stage"
        onPointerDown={(event) => {
          if (event.button !== 0 || !scene.current) return;
          dragging.current = { x: event.clientX, y: event.clientY };
          event.currentTarget.setPointerCapture(event.pointerId);
        }}
        onPointerMove={(event) => {
          if (!scene.current) return;
          if (dragging.current) {
            const dx = (event.clientX - dragging.current.x) * 0.008;
            const dy = (event.clientY - dragging.current.y) * 0.008;
            dragging.current = { x: event.clientX, y: event.clientY };
            scene.current.drag(dx, dy);
            return;
          }
          if (reduce() || event.pointerType !== "mouse") return;
          const box = event.currentTarget.getBoundingClientRect();
          scene.current.pointer(
            (event.clientX - box.left) / box.width - 0.5,
            (event.clientY - box.top) / box.height - 0.5,
          );
        }}
        onPointerUp={() => {
          dragging.current = null;
        }}
        onPointerLeave={() => {
          dragging.current = null;
          scene.current?.pointer(0, 0);
        }}
        onDoubleClick={() => scene.current?.resetOrbit()}
      >
        <img
          className={`sculpture-poster ${ready ? "hidden" : ""}`}
          src={asset(isOpen && failed ? "sculpture-open.webp" : "sculpture.webp")}
          width="906"
          height="675"
          alt=""
          aria-hidden="true"
          fetchPriority="high"
        />
        <div ref={host} className="canvas-host" aria-hidden="true" />
        <div className="disk-shadow" />
        <span className="sculpture-label label-top">
          {mode === "vitals" ? (
            <>
              CPU · RAM · Disk
              <br />
              <strong>Live in your menu bar.</strong>
            </>
          ) : (
            <>
              Less weight.
              <br />
              <strong>More possibility.</strong>
            </>
          )}
        </span>
        <span className="sculpture-label label-bottom">
          <span className={`color-key ${mode === "vitals" ? "is-sea" : ""}`} />
          {mode === "vitals"
            ? "Glass telemetry halo"
            : "Caches & build ballast"}
        </span>
      </div>

      <div className="sculpture-controls" role="group" aria-label="3D sculpture view">
        <button
          type="button"
          className={`sculpture-pill ${mode === "packed" ? "is-active" : ""}`}
          disabled={!hydrated}
          onClick={() => selectMode("packed")}
          aria-pressed={mode === "packed"}
        >
          <IconStack2 size={15} />
          Packed
        </button>
        <button
          type="button"
          className={`sculpture-control ${mode === "open" ? "is-active" : ""}`}
          disabled={!hydrated}
          onClick={() => selectMode(mode === "open" ? "packed" : "open")}
          aria-pressed={mode === "open"}
          aria-describedby="sculpture-status"
        >
          {mode === "open" ? (
            <IconRotateClockwise size={15} />
          ) : (
            <IconArrowUpRight size={15} />
          )}
          {mode === "open" ? "Reassemble" : "Drop ballast"}
        </button>
        <button
          type="button"
          className={`sculpture-pill ${mode === "vitals" ? "is-active" : ""}`}
          disabled={!hydrated}
          onClick={() => selectMode("vitals")}
          aria-pressed={mode === "vitals"}
        >
          <IconActivity size={15} />
          Live vitals
        </button>
      </div>

      <span id="sculpture-status" className="demo-caption" role="status">
        {loading
          ? "Loading interactive 3D studio…"
          : failed
            ? "Static render · WebGL unavailable on this device"
            : "Interactive 3D · drag to orbit, double-click to reset"}
      </span>
    </div>
  );
}
