"use client";

import { Canvas, useFrame, useThree } from "@react-three/fiber";
import { useEffect, useMemo, useRef } from "react";
import * as THREE from "three";
import { RoomEnvironment } from "three/addons/environments/RoomEnvironment.js";

import { BEZEL_SHARE, CM_PER_UNIT } from "@/components/create/geometry";
import {
  bodyGeometry,
  DEPTH,
  type SlabSize,
  screenGeometry,
} from "@/components/phone/stage/slab";
import { stageTones } from "@/components/phone/stage/tones";

/**
 * The device being made, as one matte slab standing on a drafting grid.
 *
 * The grid is ruled in real centimetres (fine lines every 1 cm, heavier every
 * 5 cm) and the camera pulls back to fit whatever stands on it, so a tablet
 * reads as bigger than a phone by the grid it covers, not by a label.
 *
 * The slab's width and height ease toward the chosen model's, so changing the
 * model or the form factor morphs the object rather than swapping it. A change
 * of RAM, storage or cores turns it to show its side for a beat. Under reduced
 * motion every value lands at once. The frame loop only runs while something
 * is still moving, and not at all while the stage is off screen.
 */

export type Point = [number, number];

/** The glass, projected to canvas pixels: top-left, top-right, bottom-right, bottom-left. */
export interface Projected {
  tl: Point;
  tr: Point;
  br: Point;
  bl: Point;
}

export interface StageSceneProps {
  size: SlabSize;
  foldable: boolean;
  /** False when the stage is off screen: no frames at all. */
  active: boolean;
  reduced: boolean;
  dark: boolean;
  /** Any change turns the slab to show its side. */
  turn: string;
  /** 0..1: how much of a create has run. Lights the glass. */
  glow: number;
  /** Share of the stage height the slab fills. */
  fill: number;
  onProject: (points: Projected | null) => void;
}

const FOV = 30;
const TAN = Math.tan((FOV / 2) * (Math.PI / 180));
/** A quarter turn short of square, so the right edge reads as a solid. */
const REST_YAW = -0.34;
/** Almost edge-on: the thickness faces the viewer. */
const SIDE_YAW = -1.22;
const TILT = -0.04;
const LIFT = 0.05;
const TURN_HOLD_MS = 1100;
const GRID_CM = 120;

export default function StageScene(props: StageSceneProps) {
  return (
    <Canvas
      dpr={[1, 2]}
      frameloop={props.active ? "demand" : "never"}
      gl={{ antialias: true, alpha: true, powerPreference: "low-power" }}
      camera={{ fov: FOV, position: [0, 1.6, 7], near: 0.05, far: 80 }}
      onCreated={({ gl }) => {
        gl.toneMapping = THREE.ACESFilmicToneMapping;
        gl.toneMappingExposure = 1.05;
      }}
    >
      <Rig {...props} />
    </Canvas>
  );
}

interface Motion {
  w: number;
  h: number;
  yaw: number;
  glow: number;
  turnUntil: number;
}

function Rig({
  size,
  foldable,
  active,
  reduced,
  dark,
  turn,
  glow,
  fill,
  onProject,
}: StageSceneProps) {
  const { scene, invalidate, gl } = useThree();
  const group = useRef<THREE.Group>(null);
  const shape = useRef<THREE.Group>(null);
  const glass = useRef<THREE.Mesh>(null);
  const pool = useRef<THREE.Mesh>(null);
  const motion = useRef<Motion>({
    w: size.width,
    h: size.height,
    yaw: REST_YAW,
    glow: 0,
    turnUntil: 0,
  });
  const goal = useRef({ size, glow, reduced, fill });
  goal.current = { size, glow, reduced, fill };
  const report = useRef(onProject);
  report.current = onProject;
  const firstTurn = useRef(true);
  // Every shade from the named ramp tokens, as on the fleet stage.
  const tones = useMemo(() => stageTones(dark), [dark]);
  const ground = tones.fog;

  useEffect(() => {
    scene.fog = new THREE.Fog(ground, 6, 14);
    invalidate();
  }, [scene, ground, invalidate]);

  // A soft studio room to reflect, so matte and glass read as different materials.
  useEffect(() => {
    const generator = new THREE.PMREMGenerator(gl);
    const room = new RoomEnvironment();
    const target = generator.fromScene(room, 0.04);
    scene.environment = target.texture;
    room.dispose();
    generator.dispose();
    invalidate();
    return () => {
      scene.environment = null;
      target.dispose();
    };
  }, [gl, scene, invalidate]);

  useEffect(() => {
    scene.environmentIntensity = dark ? 0.32 : 0.55;
    invalidate();
  }, [scene, dark, invalidate]);

  // A new shape: under reduced motion it is simply there.
  useEffect(() => {
    if (reduced) {
      motion.current.w = size.width;
      motion.current.h = size.height;
    }
    invalidate();
  }, [size.width, size.height, reduced, invalidate]);

  useEffect(() => {
    void turn;
    if (firstTurn.current) {
      firstTurn.current = false;
      return;
    }
    if (reduced) return;
    motion.current.turnUntil = performance.now() + TURN_HOLD_MS;
    invalidate();
  }, [turn, reduced, invalidate]);

  useEffect(() => {
    void active;
    void glow;
    void fill;
    invalidate();
  }, [active, glow, fill, invalidate]);

  useEffect(() => () => report.current(null), []);

  const bodyMaterial = useMemo(
    () =>
      new THREE.MeshStandardMaterial({
        color: tones.body,
        roughness: dark ? 0.5 : 0.58,
        metalness: dark ? 0.3 : 0.08,
      }),
    [dark, tones],
  );
  const glassMaterial = useMemo(
    () =>
      new THREE.MeshStandardMaterial({
        color: tones.glass,
        roughness: 0.16,
        metalness: 0.62,
        emissive: new THREE.Color(tones.sky),
        emissiveIntensity: 0,
      }),
    [tones],
  );
  const poolMaterial = useMemo(
    () =>
      new THREE.MeshBasicMaterial({
        map: poolTexture(),
        transparent: true,
        depthWrite: false,
        color: dark ? tones.sky : tones.shadow,
        opacity: dark ? 0.22 : 0.42,
        blending: dark ? THREE.AdditiveBlending : THREE.NormalBlending,
      }),
    [dark, tones],
  );
  useEffect(
    () => () => {
      bodyMaterial.dispose();
      glassMaterial.dispose();
      poolMaterial.dispose();
    },
    [bodyMaterial, glassMaterial, poolMaterial],
  );

  const grids = useMemo(() => {
    const span = GRID_CM / CM_PER_UNIT;
    const fine = new THREE.GridHelper(
      span,
      GRID_CM,
      tones.gridMinor,
      tones.gridMinor,
    );
    const bold = new THREE.GridHelper(
      span,
      GRID_CM / 5,
      tones.gridMajor,
      tones.gridMajor,
    );
    bold.position.y = 0.001;
    return [fine, bold];
  }, [tones]);
  useEffect(
    () => () => {
      for (const grid of grids) {
        grid.geometry.dispose();
        (grid.material as THREE.Material).dispose();
      }
    },
    [grids],
  );

  const corners = useMemo(
    () => [0, 1, 2, 3].map(() => new THREE.Vector3()),
    [],
  );

  useFrame((state, delta) => {
    const m = motion.current;
    const want = goal.current;
    const node = group.current;
    if (!node) return;
    const dt = Math.min(delta, 0.05);
    const ease = want.reduced ? 1 : 1 - Math.exp(-dt * 9);
    const turnEase = want.reduced ? 1 : 1 - Math.exp(-dt * 7);
    const now = performance.now();
    const turning = !want.reduced && now < m.turnUntil;

    m.w += (want.size.width - m.w) * ease;
    m.h += (want.size.height - m.h) * ease;
    m.yaw += ((turning ? SIDE_YAW : REST_YAW) - m.yaw) * turnEase;
    m.glow += (want.glow - m.glow) * ease;

    const settled =
      !turning &&
      Math.abs(want.size.width - m.w) < 1e-4 &&
      Math.abs(want.size.height - m.h) < 1e-4 &&
      Math.abs(REST_YAW - m.yaw) < 1e-4 &&
      Math.abs(want.glow - m.glow) < 1e-3;
    if (settled) {
      m.w = want.size.width;
      m.h = want.size.height;
      m.yaw = REST_YAW;
      m.glow = want.glow;
    }

    // The geometry is built for the goal shape; the scale carries the morph.
    shape.current?.scale.set(m.w / want.size.width, m.h / want.size.height, 1);
    glassMaterial.emissiveIntensity = m.glow * 0.5;

    node.position.set(0, m.h / 2 + LIFT, 0);
    node.rotation.set(TILT, m.yaw, 0);

    if (pool.current) {
      pool.current.scale.set(m.w * 1.9, Math.max(0.5, m.w * 0.7), 1);
    }

    // Fit the camera to the slab: the shape stays framed and the grid shows the scale.
    const aspect = state.size.width / Math.max(1, state.size.height);
    const byHeight = m.h / want.fill / (2 * TAN);
    const byWidth = (m.w * 1.25) / 0.62 / (2 * TAN * aspect);
    const distance = Math.max(byHeight, byWidth);
    const camera = state.camera;
    camera.position.set(0, m.h / 2 + distance * 0.3, distance);
    camera.lookAt(0, m.h / 2 - m.h * 0.06, 0);
    if (scene.fog instanceof THREE.Fog) {
      scene.fog.near = distance * 0.85;
      scene.fog.far = distance * 1.9;
    }

    // Project the glass so the drawing's dimension lines sit on its edges.
    const screen = glass.current;
    if (screen) {
      node.updateWorldMatrix(true, true);
      camera.updateMatrixWorld();
      const bezel = want.size.width * BEZEL_SHARE;
      const hw = want.size.width / 2 - bezel;
      const hh = want.size.height / 2 - bezel;
      const z = DEPTH / 2 + 0.002;
      corners[0].set(-hw, hh, z);
      corners[1].set(hw, hh, z);
      corners[2].set(hw, -hh, z);
      corners[3].set(-hw, -hh, z);
      const px = (vector: THREE.Vector3): Point => {
        vector.applyMatrix4(screen.matrixWorld).project(camera);
        return [
          ((vector.x + 1) / 2) * state.size.width,
          ((1 - vector.y) / 2) * state.size.height,
        ];
      };
      report.current({
        tl: px(corners[0]),
        tr: px(corners[1]),
        br: px(corners[2]),
        bl: px(corners[3]),
      });
    }

    if (!settled) invalidate();
  });

  return (
    <>
      <hemisphereLight args={[tones.sky, tones.bounce, dark ? 0.6 : 1.15]} />
      <directionalLight
        position={[3.2, 4.2, 4.6]}
        intensity={dark ? 2.2 : 2.3}
      />
      <directionalLight
        position={[-4, 1.6, -2.4]}
        intensity={dark ? 2.4 : 1.1}
      />
      <directionalLight position={[0, -1, 3]} intensity={dark ? 0.25 : 0.35} />
      {grids.map((grid) => (
        <primitive key={grid.id} object={grid} />
      ))}
      <mesh
        ref={pool}
        rotation={[-Math.PI / 2, 0, 0]}
        position={[0, 0.003, 0]}
        material={poolMaterial}
      >
        <planeGeometry args={[1, 1]} />
      </mesh>
      <group ref={group}>
        <group ref={shape}>
          <mesh geometry={bodyGeometry(size)} material={bodyMaterial} />
          <mesh
            ref={glass}
            geometry={screenGeometry(size)}
            material={glassMaterial}
          />
          <Details size={size} foldable={foldable} dot={tones.cameraDot} />
        </group>
      </group>
    </>
  );
}

/** The punch-hole camera and, on a foldable, the hinge line down the glass. */
function Details({
  size,
  foldable,
  dot,
}: {
  size: SlabSize;
  foldable: boolean;
  /** The tone of the lens and the hinge line on the glass. */
  dot: string;
}) {
  const bezel = size.width * BEZEL_SHARE;
  const z = DEPTH / 2 + 0.004;
  const portrait = size.height >= size.width;
  const lens = Math.min(size.width, size.height) * 0.028;
  return (
    <>
      <mesh
        position={
          portrait
            ? [0, size.height / 2 - bezel - lens * 3.2, z]
            : [size.width / 2 - bezel - lens * 3.2, 0, z]
        }
      >
        <circleGeometry args={[lens, 24]} />
        <meshBasicMaterial color={dot} />
      </mesh>
      {foldable ? (
        <mesh position={[0, 0, z]}>
          <planeGeometry args={[0.008, size.height - bezel * 2]} />
          <meshBasicMaterial color={dot} />
        </mesh>
      ) : null}
    </>
  );
}

let poolCache: THREE.CanvasTexture | null = null;

/** A soft elliptical pool under the slab: shadow in light, light in dark. */
function poolTexture(): THREE.CanvasTexture {
  if (poolCache) return poolCache;
  const canvas = document.createElement("canvas");
  canvas.width = 128;
  canvas.height = 128;
  const context = canvas.getContext("2d");
  if (context) {
    const gradient = context.createRadialGradient(64, 64, 2, 64, 64, 64);
    // The texture is a shape in its alpha channel; the material sets its tone.
    gradient.addColorStop(0, "white");
    gradient.addColorStop(0.45, "rgb(255 255 255 / 35%)");
    gradient.addColorStop(1, "transparent");
    context.fillStyle = gradient;
    context.fillRect(0, 0, 128, 128);
  }
  poolCache = new THREE.CanvasTexture(canvas);
  return poolCache;
}
