import geometry from "./logo-geometry.json";
import type { IconProps } from "./mark";

/**
 * Two phone slabs, offset, with their overlap cut out: a device and its
 * emulated copy. Even-odd fill makes the shared window, so the mark stays one
 * flat path at every size.
 */
export function Logo({ weight: _weight, ...props }: IconProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      width="32"
      height="32"
      viewBox={geometry.viewBox}
      fill="currentColor"
      aria-hidden="true"
      focusable="false"
      {...props}
    >
      <path fillRule="evenodd" clipRule="evenodd" d={geometry.path} />
    </svg>
  );
}
