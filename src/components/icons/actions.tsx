import { type IconProps, Mark } from "./mark";

export function Clone(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M6.5 13.5H5A2 2 0 0 1 3 11.5V5a2 2 0 0 1 2-2h6.5a2 2 0 0 1 2 2v1.5" />
      <path d="M8.5 6.5h6l2.5 2.5v6a2 2 0 0 1-2 2H8.5a2 2 0 0 1-2-2V8.5a2 2 0 0 1 2-2Z" />
    </Mark>
  );
}

export function Package(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="m10 2.5 6.5 3.6v7.8L10 17.5l-6.5-3.6V6.1Z" />
      <path d="m3.5 6.1 6.5 3.6 6.5-3.6M10 9.7v7.8M6.8 4.3l6.5 3.6v3" />
    </Mark>
  );
}

export function Terminal(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M4.75 3.5h10l2.5 2.5v8.5a2 2 0 0 1-2 2H4.75a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2Z" />
      <path d="m6.25 7 3 3-3 3M11.75 13h2" />
    </Mark>
  );
}

export function Image(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="m10 2.5 7.5 4-7.5 4-7.5-4Z" />
      <path d="m2.5 10 7.5 4 7.5-4M2.5 13.5l7.5 4 7.5-4" />
    </Mark>
  );
}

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

/** A low line: minimize a window. */
export function Minimize(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M4.5 14.5h11" />
    </Mark>
  );
}

export function Play(props: IconProps) {
  return (
    <Mark {...props}>
      <path
        d="M7.3 3.8a.8.8 0 0 0-1.2.7v11a.8.8 0 0 0 1.2.7l9.2-5.5a.8.8 0 0 0 0-1.4Z"
        fill="currentColor"
        stroke="none"
      />
    </Mark>
  );
}

export function Stop(props: IconProps) {
  return (
    <Mark {...props}>
      <rect
        x="4.5"
        y="4.5"
        width="11"
        height="11"
        rx="2"
        fill="currentColor"
        stroke="none"
      />
    </Mark>
  );
}

export function Restart(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M16 9a6 6 0 1 1-1.6-3.2" />
      <path d="M15.5 2.8v4h-4" />
    </Mark>
  );
}

export function Location(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M15.5 8c0 4-5.5 9.5-5.5 9.5S4.5 12 4.5 8a5.5 5.5 0 0 1 11 0Z" />
      <circle cx="10" cy="8" r="2" />
    </Mark>
  );
}

export function Network(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M2.5 7a11.4 11.4 0 0 1 15 0M5.5 10.2a7 7 0 0 1 9 0M8.5 13.4a2.5 2.5 0 0 1 3 0" />
      <circle cx="10" cy="16.5" r="1" fill="currentColor" stroke="none" />
    </Mark>
  );
}

export function Battery(props: IconProps) {
  return (
    <Mark {...props}>
      <rect x="2.5" y="5.5" width="13" height="9" rx="2" />
      <path d="M18 8.5v3" />
      <path d="M5 8h7l-2 4H5Z" fill="currentColor" stroke="none" />
    </Mark>
  );
}
