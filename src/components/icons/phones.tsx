import { type IconProps, Mark } from "./mark";

/** Two phones, one behind the other: the tab of all phones. */
export function PhonesMark(props: IconProps) {
  return (
    <Mark {...props}>
      <rect x="3.5" y="4" width="8" height="13" rx="2" />
      <path d="M8.5 2.5h6a2 2 0 0 1 2 2V13a2 2 0 0 1-2 2" />
      <path d="M7.5 6.5h.01" strokeWidth={2} />
    </Mark>
  );
}

export function Globe(props: IconProps) {
  return (
    <Mark {...props}>
      <circle cx="10" cy="10" r="7.25" />
      <path d="M2.75 10h14.5M10 2.75c2.2 2 3.2 4.4 3.2 7.25s-1 5.25-3.2 7.25c-2.2-2-3.2-4.4-3.2-7.25S7.8 4.75 10 2.75Z" />
    </Mark>
  );
}

export function Photos(props: IconProps) {
  return (
    <Mark {...props}>
      <rect x="2.75" y="3.75" width="14.5" height="12.5" rx="2.25" />
      <circle cx="7" cy="7.75" r="1.35" />
      <path d="m3.5 14 3.75-3.25 2.5 2L13 9.25l3.75 3.5" />
    </Mark>
  );
}

export function Camera(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M2.75 7.5a2 2 0 0 1 2-2h1.5l1.1-1.75h5.3l1.1 1.75h1.5a2 2 0 0 1 2 2v6.75a2 2 0 0 1-2 2H4.75a2 2 0 0 1-2-2Z" />
      <circle cx="10" cy="10.75" r="2.9" />
    </Mark>
  );
}

export function Person(props: IconProps) {
  return (
    <Mark {...props}>
      <circle cx="10" cy="6.75" r="3.25" />
      <path d="M3.75 16.75c.6-3.1 3-4.75 6.25-4.75s5.65 1.65 6.25 4.75" />
    </Mark>
  );
}

export function Message(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M5 3.75h10A2.25 2.25 0 0 1 17.25 6v6A2.25 2.25 0 0 1 15 14.25H9.5L5.75 17.5v-3.25H5A2.25 2.25 0 0 1 2.75 12V6A2.25 2.25 0 0 1 5 3.75Z" />
    </Mark>
  );
}

export function Call(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M6.9 3.2 8.4 6.6 6.7 8.2c.9 2.1 2.9 4.1 5.1 5.1l1.6-1.7 3.4 1.5c.1 2.4-1.5 3.9-3.6 3.7C7.9 16.3 3.7 12.1 3.2 6.8 3 4.7 4.5 3.1 6.9 3.2Z" />
    </Mark>
  );
}

export function Calendar(props: IconProps) {
  return (
    <Mark {...props}>
      <rect x="3" y="4.25" width="14" height="12.75" rx="2.25" />
      <path d="M3 8.25h14M6.75 2.5v3M13.25 2.5v3" />
    </Mark>
  );
}

/** A new draw: other identifiers for the same phone. */
export function Renew(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M16.25 8.25A6.75 6.75 0 0 0 4.1 6.75M3.75 11.75A6.75 6.75 0 0 0 15.9 13.25" />
      <path d="M4 3.25v3.5h3.5M16 16.75v-3.5h-3.5" />
    </Mark>
  );
}

/** A ring with four marks: go to the pin. */
export function Crosshair(props: IconProps) {
  return (
    <Mark {...props}>
      <circle cx="10" cy="10" r="5" />
      <path d="M10 2.5V5M10 15v2.5M2.5 10H5M15 10h2.5" />
      <circle cx="10" cy="10" r="1.2" fill="currentColor" stroke="none" />
    </Mark>
  );
}
