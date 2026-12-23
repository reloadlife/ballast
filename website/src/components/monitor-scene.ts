import * as THREE from "three";
import { RoomEnvironment } from "three/examples/jsm/environments/RoomEnvironment.js";

export type MonitorFocus = "all" | "cpu" | "memory" | "io";

/**
 * Dark-studio 3D telemetry deck rendered in Three.js with Blender-style PBR
 * frosted sapphire glass, 10 animated per-core CPU crystal bars, concentric
 * 3D memory pressure torus segments, and glowing I/O waveforms.
 */
export function createMonitorScene(host: HTMLElement) {
  const renderer = new THREE.WebGLRenderer({
    alpha: true,
    antialias: true,
    powerPreference: "high-performance",
  });
  renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
  renderer.setClearColor(0x000000, 0);
  renderer.outputColorSpace = THREE.SRGBColorSpace;
  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  renderer.toneMappingExposure = 1.25;
  renderer.domElement.setAttribute("aria-hidden", "true");
  host.appendChild(renderer.domElement);

  const scene = new THREE.Scene();
  const pmrem = new THREE.PMREMGenerator(renderer);
  const envTexture = pmrem.fromScene(new RoomEnvironment(), 0.05).texture;
  scene.environment = envTexture;
  scene.environmentIntensity = 0.7;

  const camera = new THREE.PerspectiveCamera(34, 1, 0.1, 60);
  camera.position.set(0, 4.4, 8.6);
  camera.lookAt(0, 0.25, 0);

  const root = new THREE.Group();
  scene.add(root);

  scene.add(new THREE.AmbientLight(0x8ecae6, 0.45));
  const key = new THREE.DirectionalLight(0xdff4ff, 2.4);
  key.position.set(-4, 8, 6);
  scene.add(key);

  const rim = new THREE.DirectionalLight(0x38bdf8, 1.8);
  rim.position.set(5, 4, -6);
  scene.add(rim);

  const warmAccent = new THREE.PointLight(0xf06530, 5, 12);
  warmAccent.position.set(2.4, 1.8, 2.2);
  scene.add(warmAccent);

  const geometries: THREE.BufferGeometry[] = [];
  const materials: THREE.Material[] = [];
  const trackGeo = <T extends THREE.BufferGeometry>(g: T): T => {
    geometries.push(g);
    return g;
  };
  const trackMat = <T extends THREE.Material>(m: T): T => {
    materials.push(m);
    return m;
  };

  // Frosted sapphire glass base slab
  const slabMat = trackMat(
    new THREE.MeshPhysicalMaterial({
      color: 0x0c2130,
      metalness: 0.2,
      roughness: 0.18,
      clearcoat: 1.0,
      clearcoatRoughness: 0.1,
      transparent: true,
      opacity: 0.92,
    }),
  );
  const slab = new THREE.Mesh(
    trackGeo(new THREE.BoxGeometry(6.2, 0.16, 3.8)),
    slabMat,
  );
  slab.position.y = -0.14;
  root.add(slab);

  // Subtle bathymetry contour rings beneath the glass slab
  const contourMat = trackMat(
    new THREE.MeshBasicMaterial({
      color: 0x3b86ab,
      transparent: true,
      opacity: 0.22,
    }),
  );
  [2.5, 3.2, 3.9].forEach((radius) => {
    const ring = new THREE.Mesh(
      trackGeo(new THREE.TorusGeometry(radius, 0.008, 8, 80)),
      contourMat,
    );
    ring.rotation.x = Math.PI / 2;
    ring.position.y = -0.24;
    root.add(ring);
  });

  // 10 per-core 3D CPU crystal bars (left side of the deck)
  const cpuGroup = new THREE.Group();
  cpuGroup.position.set(-1.35, 0, 0.15);
  root.add(cpuGroup);

  const barGeo = trackGeo(new THREE.BoxGeometry(0.24, 1, 0.24));
  barGeo.translate(0, 0.5, 0);

  const cpuBars: {
    mesh: THREE.Mesh;
    phase: number;
    speed: number;
    base: number;
  }[] = [];

  for (let i = 0; i < 10; i++) {
    const isPeak = i === 1 || i === 4;
    const mat = trackMat(
      new THREE.MeshPhysicalMaterial({
        color: isPeak ? 0xf06530 : i < 6 ? 0x38bdf8 : 0x6cb5d6,
        emissive: isPeak ? 0x6b2006 : 0x0e4466,
        emissiveIntensity: 0.45,
        roughness: 0.16,
        metalness: 0.25,
        clearcoat: 1.0,
      }),
    );
    const mesh = new THREE.Mesh(barGeo, mat);
    const col = i % 5;
    const row = Math.floor(i / 5);
    mesh.position.set((col - 2) * 0.48, -0.05, (row - 0.5) * 0.62);
    cpuGroup.add(mesh);
    cpuBars.push({
      mesh,
      phase: i * 0.85,
      speed: 1.4 + (i % 4) * 0.35,
      base: 0.35 + (i % 3) * 0.24,
    });
  }

  // Concentric 3D Memory Pressure rings (right side of the deck)
  const memGroup = new THREE.Group();
  memGroup.position.set(1.55, 0.68, 0.05);
  memGroup.rotation.x = -0.35;
  root.add(memGroup);

  const memSegments = [
    { start: 0, len: 2.3, color: 0x164e70, radius: 1.02 },
    { start: 2.42, len: 1.45, color: 0x38bdf8, radius: 1.02 },
    { start: 3.98, len: 1.05, color: 0x6cb5d6, radius: 1.02 },
    { start: 5.14, len: 0.85, color: 0xf06530, radius: 1.02 },
  ];

  const memArcs: THREE.Mesh[] = memSegments.map((seg) => {
    const mat = trackMat(
      new THREE.MeshPhysicalMaterial({
        color: seg.color,
        emissive: seg.color,
        emissiveIntensity: 0.28,
        roughness: 0.18,
        metalness: 0.3,
        clearcoat: 1.0,
      }),
    );
    const geo = trackGeo(new THREE.TorusGeometry(seg.radius, 0.13, 24, 48, seg.len));
    const mesh = new THREE.Mesh(geo, mat);
    mesh.rotation.z = seg.start;
    memGroup.add(mesh);
    return mesh;
  });

  const memCore = new THREE.Mesh(
    trackGeo(new THREE.OctahedronGeometry(0.32, 2)),
    trackMat(
      new THREE.MeshPhysicalMaterial({
        color: 0xa2d6e9,
        metalness: 0.65,
        roughness: 0.15,
        clearcoat: 1.0,
      }),
    ),
  );
  memGroup.add(memCore);

  // Sweeping 3D Network & Disk I/O glow ribbon along front edge
  const ioGroup = new THREE.Group();
  ioGroup.position.set(0, 0.04, 1.38);
  root.add(ioGroup);

  const wavePointsCount = 32;
  const makeWave = (color: number, zOffset: number) => {
    const positions = new Float32Array(wavePointsCount * 3);
    const geo = trackGeo(new THREE.BufferGeometry());
    geo.setAttribute("position", new THREE.BufferAttribute(positions, 3));
    const mat = trackMat(
      new THREE.LineBasicMaterial({ color, transparent: true, opacity: 0.92 }),
    );
    const line = new THREE.Line(geo, mat);
    line.position.z = zOffset;
    ioGroup.add(line);
    return { geo, positions };
  };

  const netWave = makeWave(0x38bdf8, 0);
  const diskWave = makeWave(0xf06530, -0.22);

  let focus: MonitorFocus = "all";
  let pointerX = 0;
  let pointerY = 0;
  let smoothX = 0;
  let smoothY = 0;
  let reducedMotion = false;
  let visible = true;
  let disposed = false;
  let rafId: number | null = null;
  let elapsed = 0;
  let lastTime = performance.now();

  const targetCam = new THREE.Vector3(0, 4.4, 8.6);
  const targetLook = new THREE.Vector3(0, 0.25, 0);
  const currentLook = new THREE.Vector3(0, 0.25, 0);

  const updateTargets = () => {
    switch (focus) {
      case "cpu":
        targetCam.set(-1.7, 3.6, 6.2);
        targetLook.set(-1.35, 0.55, 0.15);
        break;
      case "memory":
        targetCam.set(1.8, 3.4, 6.0);
        targetLook.set(1.55, 0.65, 0.05);
        break;
      case "io":
        targetCam.set(0, 2.9, 6.8);
        targetLook.set(0, 0.2, 1.1);
        break;
      default:
        targetCam.set(0, 4.4, 8.6);
        targetLook.set(0, 0.25, 0);
        break;
    }
  };

  const updateWave = (
    wave: { geo: THREE.BufferGeometry; positions: Float32Array },
    timeSec: number,
    freq: number,
    phase: number,
    amp: number,
  ) => {
    for (let i = 0; i < wavePointsCount; i++) {
      const u = i / (wavePointsCount - 1);
      const x = (u - 0.5) * 5.4;
      const envelope = Math.sin(u * Math.PI);
      const y =
        0.12 +
        envelope *
          amp *
          (0.5 +
            0.5 * Math.sin(u * Math.PI * freq - timeSec * 2.4 + phase) *
              Math.cos(u * Math.PI * 1.8 + timeSec * 0.9));
      wave.positions[i * 3] = x;
      wave.positions[i * 3 + 1] = y;
      wave.positions[i * 3 + 2] = 0;
    }
    wave.geo.attributes.position.needsUpdate = true;
  };

  const renderFrame = (timeSec: number) => {
    root.rotation.y = smoothX * 0.28 + (reducedMotion ? 0 : Math.sin(timeSec * 0.45) * 0.06);
    root.rotation.x = smoothY * 0.14;

    for (const bar of cpuBars) {
      const wave = reducedMotion
        ? 0.65
        : 0.45 + 0.55 * Math.abs(Math.sin(timeSec * bar.speed + bar.phase));
      const h = 0.25 + bar.base * 1.45 * wave;
      bar.mesh.scale.y = h;
    }

    memGroup.rotation.z = reducedMotion ? 0.3 : timeSec * 0.28;
    memCore.rotation.y = reducedMotion ? 0.4 : -timeSec * 0.7;
    memCore.rotation.x = reducedMotion ? 0.2 : timeSec * 0.4;
    memArcs.forEach((arc, idx) => {
      arc.position.z = reducedMotion
        ? 0
        : Math.sin(timeSec * 1.5 + idx * 1.2) * 0.04;
    });

    updateWave(netWave, reducedMotion ? 1.2 : timeSec, 4.2, 0, 0.52);
    updateWave(diskWave, reducedMotion ? 2.4 : timeSec, 3.1, 1.7, 0.38);

    camera.lookAt(currentLook);
    renderer.render(scene, camera);
  };

  const tick = (now: number) => {
    if (disposed) return;
    rafId = null;
    const dt = Math.min((now - lastTime) / 1000, 0.05);
    lastTime = now;
    if (!reducedMotion) elapsed += dt;

    const lerp = reducedMotion ? 1 : 1 - Math.exp(-dt * 6.5);
    smoothX += (pointerX - smoothX) * lerp;
    smoothY += (pointerY - smoothY) * lerp;
    camera.position.lerp(targetCam, lerp);
    currentLook.lerp(targetLook, lerp);

    renderFrame(elapsed);

    const settling =
      camera.position.distanceTo(targetCam) > 0.01 ||
      Math.abs(pointerX - smoothX) > 0.002;
    if (visible && (!reducedMotion || settling)) {
      rafId = requestAnimationFrame(tick);
    }
  };

  const ensureLoop = () => {
    if (disposed || rafId !== null) return;
    lastTime = performance.now();
    rafId = requestAnimationFrame(tick);
  };

  const resize = new ResizeObserver(() => {
    const { width, height } = host.getBoundingClientRect();
    if (width <= 0 || height <= 0) return;
    renderer.setSize(width, height, false);
    camera.aspect = width / Math.max(height, 1);
    camera.updateProjectionMatrix();
    renderFrame(elapsed);
  });
  resize.observe(host);

  const intersection = new IntersectionObserver(
    (entries) => {
      visible = entries.some((e) => e.isIntersecting);
      if (visible) ensureLoop();
    },
    { threshold: 0.05 },
  );
  intersection.observe(host);

  renderFrame(0);
  ensureLoop();

  return {
    setFocus(next: MonitorFocus) {
      focus = next;
      updateTargets();
      ensureLoop();
    },
    pointer(x: number, y: number) {
      pointerX = x;
      pointerY = y;
      ensureLoop();
    },
    setReducedMotion(reduce: boolean) {
      reducedMotion = reduce;
      if (reduce) {
        camera.position.copy(targetCam);
        currentLook.copy(targetLook);
        renderFrame(elapsed);
      } else {
        ensureLoop();
      }
    },
    dispose() {
      disposed = true;
      if (rafId !== null) cancelAnimationFrame(rafId);
      resize.disconnect();
      intersection.disconnect();
      geometries.forEach((g) => g.dispose());
      materials.forEach((m) => m.dispose());
      envTexture.dispose();
      pmrem.dispose();
      renderer.dispose();
      renderer.domElement.remove();
    },
  };
}
