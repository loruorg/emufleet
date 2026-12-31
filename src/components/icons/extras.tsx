import { type IconProps, Mark } from "./mark";

/** Two bars: pause. */
export function Pause(props: IconProps) {
  return (
    <Mark {...props}>
      <path
        d="M6.4 4.2h1.8a.6.6 0 0 1 .6.6v10.4a.6.6 0 0 1-.6.6H6.4a.6.6 0 0 1-.6-.6V4.8a.6.6 0 0 1 .6-.6ZM11.8 4.2h1.8a.6.6 0 0 1 .6.6v10.4a.6.6 0 0 1-.6.6h-1.8a.6.6 0 0 1-.6-.6V4.8a.6.6 0 0 1 .6-.6Z"
        fill="currentColor"
        stroke="none"
      />
    </Mark>
  );
}

/** A phone between two motion marks: shake. */
export function Shake(props: IconProps) {
  return (
    <Mark {...props}>
      <rect x="6.5" y="3" width="7" height="14" rx="1.6" />
      <path d="M3.6 7.2 2.4 10l1.2 2.8M16.4 7.2l1.2 2.8-1.2 2.8" />
    </Mark>
  );
}

/** Two chain links: a link. */
export function Link(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M8.6 11.4a3 3 0 0 0 4.2 0l2.6-2.6a3 3 0 0 0-4.2-4.2l-.9.9" />
      <path d="M11.4 8.6a3 3 0 0 0-4.2 0l-2.6 2.6a3 3 0 0 0 4.2 4.2l.9-.9" />
    </Mark>
  );
}

/** Three dots: more. */
export function More(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M4.5 10h.01M10 10h.01M15.5 10h.01" strokeWidth={2.6} />
    </Mark>
  );
}

/** A low line: minimize a window. */
export function Minimize(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M4.5 14.5h11" />
    </Mark>
  );
}

/** A pin: keep on top. */
export function Pin(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M7.5 3.5h5M8.3 3.5l-.6 5.2-2.2 2.3h9l-2.2-2.3-.6-5.2M10 11v5.5" />
    </Mark>
  );
}

/** Four corners: full screen. */
export function FullScreen(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M3.5 7.5v-4h4M12.5 3.5h4v4M16.5 12.5v4h-4M7.5 16.5h-4v-4" />
    </Mark>
  );
}

/** Four corners turned in: leave full screen. */
export function ExitFullScreen(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M7.5 3.5v4h-4M16.5 7.5h-4v-4M12.5 16.5v-4h4M3.5 12.5h4v4" />
    </Mark>
  );
}

/** A gamepad: game controls. */
export function Gamepad(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M6.2 6h7.6a3.6 3.6 0 0 1 3.5 2.8l1 4.6a2.2 2.2 0 0 1-3.8 1.9L12.8 13H7.2l-1.7 2.3a2.2 2.2 0 0 1-3.8-1.9l1-4.6A3.6 3.6 0 0 1 6.2 6Z" />
      <path d="M6.5 8.4v2.4M5.3 9.6h2.4" />
      <path d="M13.2 9.1h.01M14.8 10.3h.01" />
    </Mark>
  );
}
