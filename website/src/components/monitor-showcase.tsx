"use client";
import { useEffect, useRef, useState } from "react";
import {
  IconCpu,
  IconDatabase,
  IconNetwork,
  IconWaveSine,
} from "@tabler/icons-react";
import type { MonitorFocus, createMonitorScene } from "./monitor-scene";

type Scene = ReturnType<typeof createMonitorScene>;

const focusTabs: { id: MonitorFocus; label: string }[] = [
  { id: "all", label: "All Vitals" },
  { id: "cpu", label: "CPU Cores" },
  { id: "memory", label: "Memory" },
  { id: "io", label: "Disk & Net" },
];

export function MonitorShowcase() {
  const host = useRef<HTMLDivElement>(null);
  const scene = useRef<Scene | null>(null);
  const [focus, setFocus] = useState<MonitorFocus>("all");
  const [hoverPeek, setHoverPeek] = useState(false);

  useEffect(() => {
    let active = true;
    const media = window.matchMedia("(prefers-reduced-motion: reduce)");

    const init = async () => {
      if (!host.current) return;
      try {
        const { createMonitorScene } = await import("./monitor-scene");
        if (!active || !host.current) return;
        const instance = createMonitorScene(host.current);
        instance.setReducedMotion(media.matches);
        scene.current = instance;
      } catch {
        // Static UI beside canvas still remains fully interactive
      }
    };

    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          void init();
          observer.disconnect();
        }
      },
      { threshold: 0.05 },
    );
    if (host.current) observer.observe(host.current);

    const onReduce = () => scene.current?.setReducedMotion(media.matches);
    media.addEventListener("change", onReduce);

    return () => {
      active = false;
      observer.disconnect();
      media.removeEventListener("change", onReduce);
      scene.current?.dispose();
      scene.current = null;
    };
  }, []);

  function pick(next: MonitorFocus) {
    setFocus(next);
    scene.current?.setFocus(next);
  }

  return (
    <div className="monitor-deck">
      <div
        className="monitor-3d-stage"
        onPointerMove={(event) => {
          if (event.pointerType !== "mouse" || !scene.current) return;
          const rect = event.currentTarget.getBoundingClientRect();
          scene.current.pointer(
            (event.clientX - rect.left) / rect.width - 0.5,
            (event.clientY - rect.top) / rect.height - 0.5,
          );
        }}
        onPointerLeave={() => scene.current?.pointer(0, 0)}
      >
        <div ref={host} className="monitor-canvas-host" aria-hidden="true" />
        <div className="monitor-stage-hud">
          <div className="monitor-tabs" role="tablist" aria-label="3D telemetry focus">
            {focusTabs.map((tab) => (
              <button
                key={tab.id}
                type="button"
                role="tab"
                aria-selected={focus === tab.id}
                className={focus === tab.id ? "is-active" : ""}
                onClick={() => pick(tab.id)}
              >
                {tab.label}
              </button>
            ))}
          </div>
          <div className="monitor-live-pills" aria-hidden="true">
            <span>
              <IconCpu size={14} /> CPU 18%
            </span>
            <span>
              <IconDatabase size={14} /> RAM 62%
            </span>
            <span>
              <IconNetwork size={14} /> ↓ 4.2 MB/s
            </span>
          </div>
        </div>
      </div>

      <div className="monitor-topbar-demo">
        <div className="macos-menubar-mock">
          <span className="mock-apple" aria-hidden="true">
            
          </span>
          <span className="mock-menus" aria-hidden="true">
            Ballast · File · View
          </span>
          <button
            type="button"
            className={`mock-status-pill ${hoverPeek ? "is-open" : ""}`}
            onMouseEnter={() => setHoverPeek(true)}
            onMouseLeave={() => setHoverPeek(false)}
            onClick={() => setHoverPeek((v) => !v)}
            aria-expanded={hoverPeek}
          >
            <IconWaveSine size={13} />
            <span>CPU 18%</span>
            <span>RAM 62%</span>
            <span>142 GB</span>
          </button>
        </div>

        <div
          className={`mock-hover-popover ${hoverPeek ? "is-elevated" : ""}`}
          onMouseEnter={() => setHoverPeek(true)}
          onMouseLeave={() => setHoverPeek(false)}
        >
          <div className="mock-popover-head">
            <div>
              <strong>Ballast Monitor</strong>
              <span>Up 4d 11h · 94% · en0</span>
            </div>
            <span className="mock-badge">Hover to peek</span>
          </div>
          <div className="mock-vitals-grid">
            <div>
              <small>CPU</small>
              <strong>18%</strong>
              <span>Usr 13% · Sys 5%</span>
            </div>
            <div>
              <small>Memory</small>
              <strong>62%</strong>
              <span>19.8 GB / 32 GB · Normal</span>
            </div>
          </div>
          <div className="mock-procs">
            <div className="mock-procs-head">
              <span>Top Processes</span>
              <span>CPU · RAM</span>
            </div>
            <div>
              <span>Xcode</span>
              <span>11.4% · 3.8 GB</span>
            </div>
            <div>
              <span>WindowServer</span>
              <span>4.2% · 1.4 GB</span>
            </div>
            <div>
              <span>OrbStack</span>
              <span>2.1% · 2.2 GB</span>
            </div>
          </div>
          <div className="mock-storage-line">
            <div>
              <span>Macintosh HD</span>
              <strong>142.4 GB available</strong>
            </div>
            <div className="mock-depth-bar" aria-hidden="true">
              <i style={{ width: "20%", background: "#14354d" }} />
              <i style={{ width: "34%", background: "#266d92" }} />
              <i style={{ width: "11%", background: "#5ba4c7" }} />
              <i style={{ width: "9%", background: "#f06530" }} />
            </div>
          </div>
        </div>
        <p className="monitor-demo-note">
          Hover the topbar strip above to peek, or click to pin — built natively
          with zero subprocess polling overhead.
        </p>
      </div>
    </div>
  );
}
