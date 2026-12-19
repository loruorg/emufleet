"use client";

import {
  Canvas,
  type ThreeEvent,
  useFrame,
  useThree,
} from "@react-three/fiber";
import {
  type MutableRefObject,
  type RefObject,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import * as THREE from "three";

import { barrierMask } from "@/components/fleet-strip/barriers";
import { usePicture } from "@/hooks/use-device-stream";
import type { Device, DevicePreset, DeviceStatusEvent } from "@/types/device";

import { ScreenArt, shadowTexture } from "./screen-art";
import {
  bodyGeometry,
  outlineGeometry,
  type SlabSize,
  screenGeometry,
  slabSizeFor,
} from "./slab";
import { type StageTones, stageTones } from "./tones";

/**
 * THE STAGE. The fleet as physical objects: one slab per device in a cover
 * flow, the selected one square to the viewer. A running device's glass is
 * lit, with its live frames on it; a stopped one is black glass. That light
 * is the whole status language here, in a product with no hue to spend.
 *
 * The carousel position is one float shared by every slab through a ref and
 * advanced in the frame loop, so dragging never re-renders React.
 *
 * The stage renders on demand. Each motion asks for its next frame with
 * `invalidate` and stops when it settles, so a still stage draws nothing.
 */
export interface FleetStageProps {
  devices: Device[];
  presets: Record<string, DevicePreset>;
  bootStatus: Record<string, DeviceStatusEvent>;
  /** The slab square to the viewer. */
  index: number;
  /** The carousel settled on another slab. */
  onIndex: (index: number) => void;
  /** The front slab was tapped. */
  onOpen: (device: Device) => void;
  /** False when the stage is off screen: the frame loop stops. */
  visible: boolean;
  dark: boolean;
  reduced: boolean;
}

interface Carousel {
  position: number;
  target: number;
  dragging: boolean;
}

/**
 * A slab this far from the carousel position or further is out of view. It
 * is hidden and its textures leave the GPU.
 */
const VIEW = 3;
/** The widest live texture. A wider picture is scaled down before upload. */
const MAX_TEXTURE = 512;
/** A booting slab repaints its art at this interval: 10 fps. */
const BOOT_FRAME_MS = 100;
/** The strength of the floor shadow under the front slab. */
const SHADOW = 0.3;
/** A motion nearer than this to its target has settled. */
const SETTLED = 0.0005;

export default function FleetStage(props: FleetStageProps) {
  const box = useRef<HTMLDivElement>(null);
  return (
    <div ref={box} className="absolute inset-0 touch-pan-y" data-swipe-ignore>
      <Canvas
        dpr={[1, 2]}
        frameloop={props.visible ? "demand" : "never"}
        gl={{ antialias: true, alpha: true, powerPreference: "low-power" }}
        camera={{ fov: 30, position: [0, 1.15, 6.6], near: 0.1, far: 40 }}
        onCreated={({ gl, camera }) => {
          camera.lookAt(0, -0.12, 0);
          gl.toneMapping = THREE.ACESFilmicToneMapping;
          gl.toneMappingExposure = 1.05;
        }}
      >
        <Scene {...props} box={box} />
      </Canvas>
    </div>
  );
}

function Scene({
  devices,
  presets,
  bootStatus,
  index,
  onIndex,
  onOpen,
  visible,
  dark,
  reduced,
  box,
}: FleetStageProps & { box: RefObject<HTMLDivElement | null> }) {
  const scene = useThree((state) => state.scene);
  const invalidate = useThree((state) => state.invalidate);
  const tones = useMemo(() => stageTones(dark), [dark]);
  const carousel = useRef<Carousel>({
    position: index,
    target: index,
    dragging: false,
  });
  const onIndexRef = useRef(onIndex);
  onIndexRef.current = onIndex;
  const count = devices.length;

  useEffect(() => {
    scene.fog = new THREE.Fog(tones.fog, 7.5, 13);
    invalidate();
  }, [scene, tones, invalidate]);

  useEffect(() => {
    carousel.current.target = index;
    if (reduced) carousel.current.position = index;
    invalidate();
  }, [index, reduced, invalidate]);

  // Drag and trackpad scroll move the carousel. A release snaps to the
  // nearest slab, carried a little further by the flick. A pointer move asks
  // for a frame, so the front slab can lean toward the pointer.
  useEffect(() => {
    const element = box.current;
    if (!element || count === 0) return;
    let drag: {
      id: number;
      x: number;
      from: number;
      lastX: number;
      lastT: number;
      velocity: number;
    } | null = null;
    const unit = () => Math.max(120, element.clientWidth * 0.36);
    const settle = (value: number) => {
      const next = Math.max(0, Math.min(count - 1, Math.round(value)));
      carousel.current.target = next;
      carousel.current.dragging = false;
      if (reduced) carousel.current.position = next;
      onIndexRef.current(next);
      invalidate();
    };

    const down = (event: PointerEvent) => {
      if (event.button !== 0) return;
      drag = {
        id: event.pointerId,
        x: event.clientX,
        from: carousel.current.position,
        lastX: event.clientX,
        lastT: event.timeStamp,
        velocity: 0,
      };
    };
    const move = (event: PointerEvent) => {
      if (!reduced) invalidate();
      if (!drag || drag.id !== event.pointerId) return;
      const dx = event.clientX - drag.x;
      if (!carousel.current.dragging && Math.abs(dx) < 5) return;
      if (!carousel.current.dragging)
        element.setPointerCapture(event.pointerId);
      carousel.current.dragging = true;
      const dt = Math.max(1, event.timeStamp - drag.lastT);
      drag.velocity = (event.clientX - drag.lastX) / dt;
      drag.lastX = event.clientX;
      drag.lastT = event.timeStamp;
      const raw = drag.from - dx / unit();
      // Rubber band past either end.
      const over = raw < 0 ? raw : raw > count - 1 ? raw - (count - 1) : 0;
      carousel.current.position = raw - over * 0.65;
      invalidate();
    };
    const up = (event: PointerEvent) => {
      if (!drag || drag.id !== event.pointerId) return;
      const flick = (drag.velocity * 260) / unit();
      drag = null;
      if (carousel.current.dragging) settle(carousel.current.position - flick);
    };

    let wheelTimer = 0;
    const wheel = (event: WheelEvent) => {
      if (Math.abs(event.deltaX) <= Math.abs(event.deltaY)) return;
      event.preventDefault();
      carousel.current.dragging = true;
      carousel.current.position = Math.max(
        -0.4,
        Math.min(
          count - 0.6,
          carousel.current.position + event.deltaX / unit(),
        ),
      );
      invalidate();
      window.clearTimeout(wheelTimer);
      wheelTimer = window.setTimeout(
        () => settle(carousel.current.position),
        90,
      );
    };

    element.addEventListener("pointerdown", down);
    element.addEventListener("pointermove", move);
    element.addEventListener("pointerup", up);
    element.addEventListener("pointercancel", up);
    element.addEventListener("wheel", wheel, { passive: false });
    return () => {
      element.removeEventListener("pointerdown", down);
      element.removeEventListener("pointermove", move);
      element.removeEventListener("pointerup", up);
      element.removeEventListener("pointercancel", up);
      element.removeEventListener("wheel", wheel);
      window.clearTimeout(wheelTimer);
    };
  }, [box, count, reduced, invalidate]);

  // The carousel eases toward its target. Priority -1 runs this before the
  // slabs, so they stand at this frame's position.
  useFrame((_, delta) => {
    const state = carousel.current;
    if (state.dragging || state.position === state.target) return;
    const step = reduced ? 1 : 1 - Math.exp(-Math.min(delta, 0.05) * 9);
    state.position += (state.target - state.position) * step;
    if (Math.abs(state.target - state.position) < SETTLED) {
      state.position = state.target;
    } else {
      invalidate();
    }
  }, -1);

  return (
    <>
      <hemisphereLight args={[tones.sky, tones.bounce, dark ? 0.55 : 1.1]} />
      <directionalLight
        position={[2.6, 3.4, 4.2]}
        intensity={dark ? 2.1 : 2.4}
      />
      <directionalLight
        position={[-3.5, 1.2, -2.5]}
        intensity={dark ? 2.6 : 1.2}
      />
      <directionalLight position={[0, -2, 3]} intensity={dark ? 0.25 : 0.4} />
      <Floor major={tones.gridMajor} minor={tones.gridMinor} />
      {devices.length === 0 ? (
        <Ghost tone={tones.ghost} reduced={reduced} />
      ) : (
        devices.map((device, slot) => {
          const preset = presets[device.preset_id];
          return (
            <Slab
              key={device.id}
              device={device}
              slot={slot}
              size={slabSizeFor(
                preset ? { width: preset.width, height: preset.height } : null,
                preset?.form_factor ?? null,
              )}
              ladder={barrierMask(bootStatus[device.id] ?? null, device.status)}
              carousel={carousel}
              tones={tones}
              dark={dark}
              reduced={reduced}
              visible={visible}
              onTap={() => {
                if (Math.round(carousel.current.target) === slot)
                  onOpen(device);
                else {
                  carousel.current.target = slot;
                  onIndex(slot);
                  invalidate();
                }
              }}
            />
          );
        })
      )}
    </>
  );
}

/** A drafting floor: a fine grid fading into the ground. */
function Floor({ major, minor }: { major: string; minor: string }) {
  const grid = useMemo(
    () => new THREE.GridHelper(26, 52, major, minor),
    [major, minor],
  );
  useEffect(() => () => grid.dispose(), [grid]);
  return <primitive object={grid} position={[0, -1.42, -2]} />;
}

function newContext(): CanvasRenderingContext2D {
  const context = document.createElement("canvas").getContext("2d");
  if (!context) throw new Error("2D canvas is unavailable");
  return context;
}

interface SlabProps {
  device: Device;
  slot: number;
  size: SlabSize;
  /** The boot barriers as a mask, from `barrierMask`. */
  ladder: number;
  carousel: MutableRefObject<Carousel>;
  tones: StageTones;
  dark: boolean;
  reduced: boolean;
  visible: boolean;
  onTap: () => void;
}

function Slab({
  device,
  slot,
  size,
  ladder,
  carousel,
  tones,
  dark,
  reduced,
  visible,
  onTap,
}: SlabProps) {
  const group = useRef<THREE.Group>(null);
  const shadow = useRef<THREE.Mesh>(null);
  const picture = usePicture(device.id);
  const art = useMemo(() => new ScreenArt(), []);
  const live = useMemo(() => {
    const texture = new THREE.Texture();
    texture.colorSpace = THREE.SRGBColorSpace;
    texture.generateMipmaps = false;
    texture.minFilter = THREE.LinearFilter;
    texture.magFilter = THREE.LinearFilter;
    // WebGL does not flip an ImageBitmap on upload, and with flipY off it
    // does not flip a canvas. So both sources go up the same way, and the
    // UV transform flips the picture.
    texture.flipY = false;
    texture.repeat.set(1, -1);
    texture.offset.set(0, 1);
    return texture;
  }, []);
  /** The size of the live texture storage. */
  const stored = useRef({ width: 0, height: 0 });
  /** Scales a wide picture down to `MAX_TEXTURE`. Made on first use. */
  const shrink = useRef<CanvasRenderingContext2D | null>(null);
  /** True while the slab is in view and its textures are on the GPU. */
  const shown = useRef(true);
  const [hasFrame, setHasFrame] = useState(false);
  const invalidate = useThree((state) => state.invalidate);
  const tilt = useRef({ x: 0, y: 0 });

  useEffect(
    () => () => {
      art.dispose();
      live.dispose();
    },
    [art, live],
  );

  // A new frame replaces the picture on the glass. A new size (a rotation)
  // needs new texture storage.
  useEffect(() => {
    if (!picture) return;
    const { bitmap } = picture;
    const scale = Math.min(1, MAX_TEXTURE / bitmap.width);
    const width = Math.round(bitmap.width * scale);
    const height = Math.round(bitmap.height * scale);
    if (stored.current.width !== width || stored.current.height !== height) {
      live.dispose();
      stored.current = { width, height };
    }
    if (scale < 1) {
      shrink.current ??= newContext();
      const context = shrink.current;
      if (context.canvas.width !== width || context.canvas.height !== height) {
        context.canvas.width = width;
        context.canvas.height = height;
      }
      context.imageSmoothingQuality = "high";
      context.drawImage(bitmap, 0, 0, width, height);
      live.image = context.canvas;
    } else {
      live.image = bitmap;
    }
    live.needsUpdate = true;
    setHasFrame(true);
    invalidate();
  }, [picture, live, invalidate]);

  useEffect(() => {
    if (device.status !== "running") setHasFrame(false);
  }, [device.status]);

  // Still states are painted once.
  useEffect(() => {
    art.draw(device.status, ladder, 0, device.display_name, tones.art);
    invalidate();
  }, [art, device.status, device.display_name, ladder, tones, invalidate]);

  // A boot repaints at 10 fps while the slab is in view.
  useEffect(() => {
    if (device.status !== "booting" || reduced || !visible) return;
    const timer = window.setInterval(() => {
      if (!shown.current) return;
      const time = performance.now() / 1000;
      art.draw("booting", ladder, time, device.display_name, tones.art);
      invalidate();
    }, BOOT_FRAME_MS);
    return () => window.clearInterval(timer);
  }, [
    art,
    device.status,
    device.display_name,
    ladder,
    reduced,
    visible,
    tones,
    invalidate,
  ]);

  const lit = device.status !== "stopped";
  const bodyMaterial = useMemo(
    () =>
      new THREE.MeshStandardMaterial({
        color: tones.body,
        roughness: dark ? 0.38 : 0.5,
        metalness: dark ? 0.55 : 0.12,
      }),
    [tones.body, dark],
  );
  useEffect(() => () => bodyMaterial.dispose(), [bodyMaterial]);
  const edge = useMemo(
    () => new THREE.LineBasicMaterial({ color: tones.edge }),
    [tones.edge],
  );
  useEffect(() => () => edge.dispose(), [edge]);
  const glass = useMemo(
    () =>
      new THREE.MeshStandardMaterial({
        color: tones.glass,
        roughness: 0.12,
        metalness: 0.7,
      }),
    [tones.glass],
  );
  useEffect(() => () => glass.dispose(), [glass]);
  const screen = useMemo(
    () => new THREE.MeshBasicMaterial({ toneMapped: false }),
    [],
  );
  useEffect(() => () => screen.dispose(), [screen]);

  useEffect(() => {
    screen.map = device.status === "running" && hasFrame ? live : art.texture;
    screen.needsUpdate = true;
    invalidate();
  }, [screen, device.status, hasFrame, live, art, invalidate]);

  useFrame((state, delta) => {
    const node = group.current;
    if (!node) return;
    const d = slot - carousel.current.position;
    const distance = Math.abs(d);
    const inView = distance < VIEW;
    node.visible = inView;
    if (shadow.current) shadow.current.visible = inView;
    if (inView !== shown.current) {
      shown.current = inView;
      // Out of view, the textures leave the GPU. Back in view, three uploads
      // them again.
      if (inView) {
        if (live.image) live.needsUpdate = true;
        art.texture.needsUpdate = true;
      } else {
        live.dispose();
        art.texture.dispose();
      }
    }
    if (!inView) return;

    const side = Math.sign(d);
    const near = Math.min(distance, 1);
    const far = Math.max(0, distance - 1);
    const x = side * (near * 1.45 + far * 0.62);
    const z = -near * 1.35 - far * 0.5;
    const front = 1 - near;

    // The front slab leans toward the pointer, as if held.
    const lean = tilt.current;
    const toX = reduced ? 0 : -state.pointer.y * 0.12 * front;
    const toY = reduced ? 0 : state.pointer.x * 0.22 * front;
    const step = reduced ? 1 : 1 - Math.exp(-Math.min(delta, 0.05) * 6);
    lean.x += (toX - lean.x) * step;
    lean.y += (toY - lean.y) * step;
    if (Math.abs(toX - lean.x) + Math.abs(toY - lean.y) < SETTLED) {
      lean.x = toX;
      lean.y = toY;
    } else {
      invalidate();
    }

    node.position.set(x, 0, z);
    node.rotation.set(lean.x, -side * near * 0.95 + lean.y, 0);

    if (shadow.current) {
      shadow.current.position.set(x, -1.41, z);
      const material = shadow.current.material as THREE.MeshBasicMaterial;
      material.opacity = SHADOW * (0.45 + 0.55 * front);
    }
  });

  const tap = (event: ThreeEvent<MouseEvent>) => {
    if (event.delta > 5) return;
    event.stopPropagation();
    onTap();
  };

  return (
    <>
      <group ref={group}>
        {/* The drawn edge: keeps a dark slab legible on a black ground. */}
        <lineSegments geometry={outlineGeometry(size)} material={edge} />
        {/* biome-ignore lint/a11y/noStaticElementInteractions: a three.js mesh, not a DOM element. */}
        <mesh
          geometry={bodyGeometry(size)}
          material={bodyMaterial}
          onClick={tap}
        />
        {/* biome-ignore lint/a11y/noStaticElementInteractions: a three.js mesh, not a DOM element. */}
        <mesh
          geometry={screenGeometry(size)}
          material={lit ? screen : glass}
          onClick={tap}
        />
        {lit ? null : (
          <mesh position={[0, size.height / 2 - size.width * 0.12, 0.059]}>
            <circleGeometry args={[size.width * 0.028, 24]} />
            <meshBasicMaterial color={tones.cameraDot} />
          </mesh>
        )}
      </group>
      <mesh
        ref={shadow}
        rotation={[-Math.PI / 2, 0, 0]}
        scale={[size.width * 1.5, 0.9, 1]}
      >
        <planeGeometry args={[1, 1]} />
        <meshBasicMaterial
          map={shadowTexture(tones.shadow)}
          transparent
          depthWrite={false}
        />
      </mesh>
    </>
  );
}

/**
 * No devices yet: a construction drawing of one, turning slowly, with its
 * dimension lines. It says what will stand here.
 */
const GHOST = slabSizeFor(null, "phone");

function Ghost({ tone, reduced }: { tone: string; reduced: boolean }) {
  const group = useRef<THREE.Group>(null);
  const invalidate = useThree((state) => state.invalidate);
  const lines = useMemo(
    () =>
      new THREE.LineDashedMaterial({
        color: tone,
        dashSize: 0.06,
        gapSize: 0.045,
      }),
    [tone],
  );
  const segments = useMemo(() => {
    const object = new THREE.LineSegments(outlineGeometry(GHOST), lines);
    object.computeLineDistances();
    return object;
  }, [lines]);
  useEffect(() => () => lines.dispose(), [lines]);

  // The turn asks for each next frame. The frame loop stops it when the stage
  // is off screen, and the next frame there starts it again.
  useEffect(() => {
    if (!reduced) invalidate();
  }, [reduced, invalidate]);
  useFrame((state) => {
    if (!group.current || reduced) return;
    group.current.rotation.y = Math.sin(state.clock.elapsedTime * 0.45) * 0.6;
    invalidate();
  });

  return (
    <group ref={group} rotation={[0.08, -0.35, 0]}>
      <primitive object={segments} />
    </group>
  );
}
