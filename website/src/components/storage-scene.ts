import * as THREE from "three";
import { RoomEnvironment } from "three/examples/jsm/environments/RoomEnvironment.js";

export type SculptureMode = "packed" | "open" | "vitals";

interface SlicePart {
  mesh: THREE.Mesh;
  layer: number;
  category: "apps" | "files" | "ballast";
  angle: number;
  baseZ: number;
}

interface FloatingShard {
  mesh: THREE.Mesh;
  angle: number;
  radius: number;
  z: number;
  speed: number;
  phase: number;
}

interface VitalOrb {
  mesh: THREE.Mesh;
  orbitRadius: number;
  angleOffset: number;
  speed: number;
  zOffset: number;
}

/**
 * Blender-studio-lit Three.js PBR hero sculpture for Ballast:
 * - PMREM RoomEnvironment softbox reflections
 * - Brushed anodized aluminum spindle core
 * - Three beveled Chart-Under-Glass platter tiers (Apps, Your Files, Ballast/Caches)
 * - Floating frosted glass orbital telemetry ring with live CPU/RAM/Disk nodes
 * - Detachable ballast micro-shards that lift free when dropping ballast
 */
export function createStorageScene(host: HTMLElement) {
  const renderer = new THREE.WebGLRenderer({
    alpha: true,
    antialias: true,
    powerPreference: "high-performance",
  });
  renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
  renderer.setClearColor(0x000000, 0);
  renderer.outputColorSpace = THREE.SRGBColorSpace;
  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  renderer.toneMappingExposure = 1.18;
  renderer.domElement.setAttribute("aria-hidden", "true");
  host.appendChild(renderer.domElement);

  const scene = new THREE.Scene();
  const pmrem = new THREE.PMREMGenerator(renderer);
  const envTexture = pmrem.fromScene(new RoomEnvironment(), 0.04).texture;
  scene.environment = envTexture;
  scene.environmentIntensity = 0.85;

  const camera = new THREE.PerspectiveCamera(32, 1, 0.1, 60);
  camera.position.set(0, 0.15, 11.4);

  const root = new THREE.Group();
  const baseRotX = -0.68;
  const baseRotY = -0.36;
  const baseRotZ = -0.24;
  root.rotation.set(baseRotX, baseRotY, baseRotZ);
  scene.add(root);

  // Three-point Blender studio softbox rig
  scene.add(new THREE.AmbientLight(0xf6f9fc, 0.55));

  const keyLight = new THREE.DirectionalLight(0xffffff, 2.8);
  keyLight.position.set(-4.5, 7.5, 9);
  scene.add(keyLight);

  const warmFill = new THREE.DirectionalLight(0xffcfb3, 1.5);
  warmFill.position.set(6, -3, 4);
  scene.add(warmFill);

  const rimLight = new THREE.DirectionalLight(0x8ecae6, 2.2);
  rimLight.position.set(1.5, 4.5, -7);
  scene.add(rimLight);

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

  // Physical PBR materials inspired by Blender Cycles product renders
  const aluminumMat = trackMat(
    new THREE.MeshPhysicalMaterial({
      color: 0xdce2e8,
      metalness: 0.82,
      roughness: 0.24,
      clearcoat: 0.5,
      clearcoatRoughness: 0.2,
    }),
  );

  const darkCoreMat = trackMat(
    new THREE.MeshPhysicalMaterial({
      color: 0x0f2537,
      metalness: 0.55,
      roughness: 0.28,
      clearcoat: 0.8,
      clearcoatRoughness: 0.15,
    }),
  );

  const appsMat = trackMat(
    new THREE.MeshPhysicalMaterial({
      color: 0x163b54,
      metalness: 0.28,
      roughness: 0.22,
      clearcoat: 0.9,
      clearcoatRoughness: 0.14,
    }),
  );

  const filesMat = trackMat(
    new THREE.MeshPhysicalMaterial({
      color: 0x3b86ab,
      metalness: 0.18,
      roughness: 0.24,
      clearcoat: 0.85,
      clearcoatRoughness: 0.16,
    }),
  );

  const ballastMat = trackMat(
    new THREE.MeshPhysicalMaterial({
      color: 0xf06530,
      metalness: 0.16,
      roughness: 0.2,
      clearcoat: 1.0,
      clearcoatRoughness: 0.1,
      emissive: 0x5c1a04,
      emissiveIntensity: 0.16,
    }),
  );

  const glassRingMat = trackMat(
    new THREE.MeshPhysicalMaterial({
      color: 0xd8effa,
      metalness: 0.05,
      roughness: 0.12,
      transmission: 0.72,
      thickness: 0.55,
      ior: 1.46,
      transparent: true,
      opacity: 0.86,
      clearcoat: 1.0,
      clearcoatRoughness: 0.08,
    }),
  );

  const tickMat = trackMat(
    new THREE.MeshStandardMaterial({
      color: 0x6cb5d6,
      metalness: 0.4,
      roughness: 0.25,
      emissive: 0x22668a,
      emissiveIntensity: 0.45,
    }),
  );

  // Central machined aluminum spindle hub
  const hubGroup = new THREE.Group();
  root.add(hubGroup);

  const spindle = new THREE.Mesh(
    trackGeo(new THREE.CylinderGeometry(0.68, 0.68, 1.56, 64)),
    aluminumMat,
  );
  spindle.rotation.x = Math.PI / 2;
  hubGroup.add(spindle);

  const innerCap = new THREE.Mesh(
    trackGeo(new THREE.CylinderGeometry(0.42, 0.42, 1.62, 48)),
    darkCoreMat,
  );
  innerCap.rotation.x = Math.PI / 2;
  hubGroup.add(innerCap);

  const spindleRingTop = new THREE.Mesh(
    trackGeo(new THREE.TorusGeometry(0.56, 0.032, 24, 64)),
    aluminumMat,
  );
  spindleRingTop.position.z = 0.8;
  hubGroup.add(spindleRingTop);

  // Three sculpted storage platter tiers
  const parts: SlicePart[] = [];
  const sliceSpecs: {
    fraction: number;
    category: "apps" | "files" | "ballast";
    mat: THREE.Material;
  }[] = [
    { fraction: 0.41, category: "apps", mat: appsMat },
    { fraction: 0.34, category: "files", mat: filesMat },
    { fraction: 0.25, category: "ballast", mat: ballastMat },
  ];

  for (let layer = 0; layer < 3; layer++) {
    let start = layer * 0.14;
    const outerRadius = 2.08 - layer * 0.04;
    const innerRadius = 0.94;
    for (const spec of sliceSpecs) {
      const end = start + spec.fraction * Math.PI * 2;
      const gap = 0.032;
      const shape = new THREE.Shape();
      shape.absarc(0, 0, outerRadius, start + gap, end - gap, false);
      shape.absarc(0, 0, innerRadius, end - gap, start + gap, true);
      shape.closePath();

      const geometry = trackGeo(
        new THREE.ExtrudeGeometry(shape, {
          depth: 0.28,
          bevelEnabled: true,
          bevelSegments: 5,
          steps: 1,
          bevelSize: 0.068,
          bevelThickness: 0.068,
          curveSegments: 56,
        }),
      );
      const mesh = new THREE.Mesh(geometry, spec.mat);
      const baseZ = (layer - 1) * 0.48 - 0.14;
      mesh.position.z = baseZ;
      root.add(mesh);

      parts.push({
        mesh,
        layer,
        category: spec.category,
        angle: (start + end) / 2,
        baseZ,
      });
      start = end;
    }
  }

  // Floating frosted glass telemetry halo + precision radial tick marks
  const telemetryGroup = new THREE.Group();
  root.add(telemetryGroup);

  const glassHalo = new THREE.Mesh(
    trackGeo(new THREE.TorusGeometry(2.68, 0.085, 32, 96)),
    glassRingMat,
  );
  telemetryGroup.add(glassHalo);

  const fineWireRing = new THREE.Mesh(
    trackGeo(new THREE.TorusGeometry(2.92, 0.012, 16, 96)),
    tickMat,
  );
  telemetryGroup.add(fineWireRing);

  const tickGeo = trackGeo(new THREE.BoxGeometry(0.03, 0.11, 0.02));
  for (let i = 0; i < 36; i++) {
    const a = (i / 36) * Math.PI * 2;
    const tick = new THREE.Mesh(tickGeo, tickMat);
    tick.position.set(Math.cos(a) * 2.92, Math.sin(a) * 2.92, 0);
    tick.rotation.z = a + Math.PI / 2;
    telemetryGroup.add(tick);
  }

  // Orbiting CPU / RAM / Storage vital orbs
  const orbColors = [0x38bdf8, 0x2dd4bf, 0xf06530];
  const orbs: VitalOrb[] = orbColors.map((hex, idx) => {
    const mat = trackMat(
      new THREE.MeshPhysicalMaterial({
        color: hex,
        emissive: hex,
        emissiveIntensity: 0.65,
        roughness: 0.15,
        metalness: 0.1,
        clearcoat: 1.0,
      }),
    );
    const mesh = new THREE.Mesh(trackGeo(new THREE.SphereGeometry(0.11, 24, 24)), mat);
    telemetryGroup.add(mesh);
    return {
      mesh,
      orbitRadius: 2.68 + idx * 0.12,
      angleOffset: (idx * Math.PI * 2) / 3,
      speed: 0.42 + idx * 0.12,
      zOffset: (idx - 1) * 0.24,
    };
  });

  // Floating ballast micro-shards that drift free when dropping ballast
  const shardsGroup = new THREE.Group();
  root.add(shardsGroup);
  const shardGeo = trackGeo(new THREE.OctahedronGeometry(0.085, 0));
  const shards: FloatingShard[] = Array.from({ length: 14 }, (_, i) => {
    const mesh = new THREE.Mesh(shardGeo, i % 3 === 0 ? aluminumMat : ballastMat);
    const angle = 4.6 + (i / 14) * 1.9;
    const radius = 2.0 + (i % 4) * 0.22;
    const z = ((i % 5) - 2) * 0.24;
    shardsGroup.add(mesh);
    return { mesh, angle, radius, z, speed: 0.7 + (i % 3) * 0.25, phase: i * 0.65 };
  });

  // Interactive & animation state
  let openProgress = 0;
  let vitalsProgress = 0;
  let targetOpen = 0;
  let targetVitals = 0;
  let pointerX = 0;
  let pointerY = 0;
  let dragYaw = 0;
  let dragPitch = 0;
  let smoothPointerX = 0;
  let smoothPointerY = 0;
  let smoothDragYaw = 0;
  let smoothDragPitch = 0;
  let reducedMotion = false;
  let visible = true;
  let disposed = false;
  let rafId: number | null = null;
  let elapsed = 0;
  let lastTime = performance.now();

  const applyFrame = (timeSec: number) => {
    const breathe = reducedMotion ? 0 : Math.sin(timeSec * 1.15) * 0.08;
    const idleTwist = reducedMotion ? 0 : Math.sin(timeSec * 0.55) * 0.05;

    root.position.y = breathe;
    root.rotation.x =
      baseRotX +
      smoothPointerY * 0.18 +
      smoothDragPitch +
      vitalsProgress * 0.22;
    root.rotation.y =
      baseRotY +
      smoothPointerX * 0.22 +
      smoothDragYaw +
      idleTwist +
      vitalsProgress * 0.35;
    root.rotation.z = baseRotZ + vitalsProgress * 0.14;

    for (const part of parts) {
      const isBallast = part.category === "ballast";
      const radialLift = isBallast
        ? openProgress * 0.88
        : openProgress * 0.08 + vitalsProgress * 0.06;
      const layerSpread = (part.layer - 1) * (0.48 + openProgress * 0.34 + vitalsProgress * 0.18);
      const ballastZBoost = isBallast ? openProgress * 0.34 : 0;
      const microBob =
        !reducedMotion && isBallast && openProgress > 0.05
          ? Math.sin(timeSec * 2.1 + part.layer * 1.4) * 0.05 * openProgress
          : 0;

      part.mesh.position.set(
        Math.cos(part.angle) * radialLift,
        Math.sin(part.angle) * radialLift,
        layerSpread - 0.14 + ballastZBoost + microBob,
      );
      part.mesh.rotation.z = isBallast ? openProgress * 0.12 : 0;
    }

    // Telemetry glass ring expands and comes alive in Vitals mode
    const ringScale = 0.96 + vitalsProgress * 0.14 + openProgress * 0.05;
    telemetryGroup.scale.setScalar(ringScale);
    telemetryGroup.rotation.z = reducedMotion
      ? vitalsProgress * 0.8
      : timeSec * (0.14 + vitalsProgress * 0.26);
    telemetryGroup.rotation.x = 0.28 + vitalsProgress * 0.36;

    for (const orb of orbs) {
      const a =
        orb.angleOffset + (reducedMotion ? 0 : timeSec * orb.speed * (1 + vitalsProgress));
      const pulse = 0.85 + vitalsProgress * 0.45 + (reducedMotion ? 0 : Math.sin(timeSec * 3 + orb.angleOffset) * 0.12);
      orb.mesh.position.set(
        Math.cos(a) * orb.orbitRadius,
        Math.sin(a) * orb.orbitRadius,
        orb.zOffset * (0.5 + vitalsProgress),
      );
      orb.mesh.scale.setScalar(pulse);
    }

    // Floating shards emerge smoothly as ballast drops
    for (const shard of shards) {
      const s = openProgress;
      shard.mesh.visible = s > 0.02;
      if (s > 0.02) {
        const drift = reducedMotion ? 0 : Math.sin(timeSec * shard.speed + shard.phase) * 0.14;
        const r = shard.radius + s * 1.15 + drift;
        shard.mesh.position.set(
          Math.cos(shard.angle) * r,
          Math.sin(shard.angle) * r,
          shard.z + s * 0.45 + drift * 0.6,
        );
        shard.mesh.scale.setScalar(Math.max(s * 0.95, 0.001));
        shard.mesh.rotation.set(timeSec * shard.speed, timeSec * 0.9, shard.phase);
      }
    }

    renderer.render(scene, camera);
  };

  const tick = (now: number) => {
    if (disposed) return;
    rafId = null;
    const dt = Math.min((now - lastTime) / 1000, 0.05);
    lastTime = now;
    if (!reducedMotion) elapsed += dt;

    const lerp = reducedMotion ? 1 : 1 - Math.exp(-dt * 7.5);
    openProgress += (targetOpen - openProgress) * lerp;
    vitalsProgress += (targetVitals - vitalsProgress) * lerp;
    smoothPointerX += (pointerX - smoothPointerX) * lerp;
    smoothPointerY += (pointerY - smoothPointerY) * lerp;
    smoothDragYaw += (dragYaw - smoothDragYaw) * lerp;
    smoothDragPitch += (dragPitch - smoothDragPitch) * lerp;

    applyFrame(elapsed);

    const settling =
      Math.abs(targetOpen - openProgress) > 0.002 ||
      Math.abs(targetVitals - vitalsProgress) > 0.002 ||
      Math.abs(pointerX - smoothPointerX) > 0.002 ||
      Math.abs(dragYaw - smoothDragYaw) > 0.002;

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
    applyFrame(elapsed);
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

  applyFrame(0);
  ensureLoop();

  return {
    setMode(mode: SculptureMode) {
      targetOpen = mode === "open" ? 1 : 0;
      targetVitals = mode === "vitals" ? 1 : 0;
      if (reducedMotion) {
        openProgress = targetOpen;
        vitalsProgress = targetVitals;
        applyFrame(elapsed);
      } else {
        ensureLoop();
      }
    },
    update(value: number) {
      targetOpen = value;
      targetVitals = 0;
      if (reducedMotion) {
        openProgress = value;
        applyFrame(elapsed);
      } else {
        ensureLoop();
      }
    },
    pointer(x: number, y: number) {
      pointerX = x;
      pointerY = y;
      ensureLoop();
    },
    drag(dx: number, dy: number) {
      dragYaw = Math.max(-0.9, Math.min(0.9, dragYaw + dx));
      dragPitch = Math.max(-0.55, Math.min(0.55, dragPitch + dy));
      ensureLoop();
    },
    resetOrbit() {
      dragYaw = 0;
      dragPitch = 0;
      ensureLoop();
    },
    setReducedMotion(reduce: boolean) {
      reducedMotion = reduce;
      if (reduce) {
        openProgress = targetOpen;
        vitalsProgress = targetVitals;
        applyFrame(elapsed);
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
