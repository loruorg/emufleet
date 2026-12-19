import * as THREE from "three";

/**
 * Geometry for a device slab: a rounded rectangle extruded into a body, and a
 * flat screen inset on its face. Built once per proportion and cached, since
 * a fleet of thirty phones is usually five or six distinct shapes.
 */

export interface SlabSize {
  width: number;
  height: number;
}

/** Body depth, in scene units. A phone is about a twentieth of its height. */
export const DEPTH = 0.11;
const BEVEL = 0.025;

function roundedRect(
  width: number,
  height: number,
  radius: number,
): THREE.Shape {
  const x = -width / 2;
  const y = -height / 2;
  const r = Math.min(radius, width / 2, height / 2);
  const shape = new THREE.Shape();
  shape.moveTo(x + r, y);
  shape.lineTo(x + width - r, y);
  shape.quadraticCurveTo(x + width, y, x + width, y + r);
  shape.lineTo(x + width, y + height - r);
  shape.quadraticCurveTo(x + width, y + height, x + width - r, y + height);
  shape.lineTo(x + r, y + height);
  shape.quadraticCurveTo(x, y + height, x, y + height - r);
  shape.lineTo(x, y + r);
  shape.quadraticCurveTo(x, y, x + r, y);
  return shape;
}

/** Corner radius as a share of width, close to a current phone's. */
function cornerFor(size: SlabSize): number {
  return Math.min(size.width, size.height) * 0.13;
}

const bodies = new Map<string, THREE.ExtrudeGeometry>();
const screens = new Map<string, THREE.ShapeGeometry>();
const outlines = new Map<string, THREE.BufferGeometry>();

const keyOf = (size: SlabSize) =>
  `${size.width.toFixed(3)}x${size.height.toFixed(3)}`;

export function bodyGeometry(size: SlabSize): THREE.ExtrudeGeometry {
  const key = keyOf(size);
  let geometry = bodies.get(key);
  if (!geometry) {
    const shape = roundedRect(
      size.width - BEVEL * 2,
      size.height - BEVEL * 2,
      cornerFor(size) - BEVEL,
    );
    geometry = new THREE.ExtrudeGeometry(shape, {
      depth: DEPTH - BEVEL * 2,
      bevelEnabled: true,
      bevelThickness: BEVEL,
      bevelSize: BEVEL,
      bevelSegments: 5,
      curveSegments: 24,
    });
    geometry.translate(0, 0, -(DEPTH - BEVEL * 2) / 2);
    geometry.computeVertexNormals();
    bodies.set(key, geometry);
  }
  return geometry;
}

/** The screen sits a hair in front of the body's face, inset by the bezel. */
export function screenGeometry(size: SlabSize): THREE.ShapeGeometry {
  const key = keyOf(size);
  let geometry = screens.get(key);
  if (!geometry) {
    const bezel = size.width * 0.045;
    const width = size.width - bezel * 2;
    const height = size.height - bezel * 2;
    geometry = new THREE.ShapeGeometry(
      roundedRect(width, height, cornerFor(size) - bezel * 0.8),
      24,
    );
    // ShapeGeometry's UVs are raw shape coordinates; a texture needs 0..1.
    const uv = geometry.attributes.uv as THREE.BufferAttribute;
    const position = geometry.attributes.position as THREE.BufferAttribute;
    for (let index = 0; index < uv.count; index += 1) {
      uv.setXY(
        index,
        (position.getX(index) + width / 2) / width,
        (position.getY(index) + height / 2) / height,
      );
    }
    uv.needsUpdate = true;
    geometry.translate(0, 0, DEPTH / 2 + 0.002);
    screens.set(key, geometry);
  }
  return geometry;
}

/**
 * The slab as a construction drawing: the front and back silhouettes, the
 * screen inset on the front, and the four corner edges joining the faces.
 * Built from the outline itself, because an edge detector finds almost no
 * edges on a body whose corners and bevels are all smooth.
 */
export function outlineGeometry(size: SlabSize): THREE.BufferGeometry {
  const key = keyOf(size);
  let geometry = outlines.get(key);
  if (!geometry) {
    const front = DEPTH / 2;
    const back = -DEPTH / 2;
    const bezel = size.width * 0.045;
    const body = roundedRect(
      size.width,
      size.height,
      cornerFor(size),
    ).getPoints(16);
    const screen = roundedRect(
      size.width - bezel * 2,
      size.height - bezel * 2,
      cornerFor(size) - bezel * 0.8,
    ).getPoints(16);
    const points: THREE.Vector3[] = [];
    const loop = (outline: THREE.Vector2[], z: number) => {
      for (let index = 0; index < outline.length; index += 1) {
        const from = outline[index];
        const to = outline[(index + 1) % outline.length];
        points.push(
          new THREE.Vector3(from.x, from.y, z),
          new THREE.Vector3(to.x, to.y, z),
        );
      }
    };
    loop(body, front);
    loop(body, back);
    loop(screen, front + 0.002);
    const x = size.width / 2;
    const y = size.height / 2 - cornerFor(size);
    for (const [cx, cy] of [
      [x, y],
      [-x, y],
      [x, -y],
      [-x, -y],
    ]) {
      points.push(
        new THREE.Vector3(cx, cy, front),
        new THREE.Vector3(cx, cy, back),
      );
    }
    geometry = new THREE.BufferGeometry().setFromPoints(points);
    outlines.set(key, geometry);
  }
  return geometry;
}

/**
 * Scene size for a device from its pixel resolution. Phones stand 2.2 units
 * tall; tablets and unfolded foldables are drawn larger so the fleet keeps
 * its real proportions relative to each other.
 */
export function slabSizeFor(
  pixels: { width: number; height: number } | null,
  formFactor: "phone" | "tablet" | "foldable" | null,
): SlabSize {
  const width = pixels?.width ?? 1080;
  const height = pixels?.height ?? 2400;
  const aspect = Math.min(width, height) / Math.max(width, height);
  const tall =
    formFactor === "tablet" ? 2.5 : formFactor === "foldable" ? 2.25 : 2.2;
  return { width: tall * aspect, height: tall };
}
