import { type IconProps, Mark } from "./mark";

/** Two ports joined by a cable: the local API and the agents on it. */
export function Connect(props: IconProps) {
  return (
    <Mark {...props}>
      <rect x="2.5" y="3" width="6" height="6" rx="1.75" />
      <rect x="11.5" y="11" width="6" height="6" rx="1.75" />
      <path d="M8.5 6h2.5a2 2 0 0 1 2 2v3M11.5 14H9a2 2 0 0 1-2-2V9" />
    </Mark>
  );
}

export function Back(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M12.5 4.5 7 10l5.5 5.5" />
    </Mark>
  );
}

/** The Android navigation Back key: an open triangle, not the app's chevron. */
export function DeviceBack(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M14.5 4.5v11L5.5 10Z" />
    </Mark>
  );
}

export function Forward(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="m7.5 4.5 5.5 5.5-5.5 5.5" />
    </Mark>
  );
}

export function Power(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M10 2.5V9" />
      <path d="M6 5a6.5 6.5 0 1 0 8 0" />
    </Mark>
  );
}

export function Rotate(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M16.5 10A6.5 6.5 0 1 1 14 4.9" />
      <path d="M14.5 2v3.5H11" />
    </Mark>
  );
}

export function Home(props: IconProps) {
  return (
    <Mark {...props}>
      <circle cx="10" cy="10" r="6" />
    </Mark>
  );
}

export function Overview(props: IconProps) {
  return (
    <Mark {...props}>
      <rect x="4" y="4" width="12" height="12" rx="2.5" />
    </Mark>
  );
}

export function VolumeUp(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M3 8v4h3l4 3.5v-11L6 8H3Z" />
      <path d="M13.5 7.5a3.5 3.5 0 0 1 0 5M15.5 5a7 7 0 0 1 0 10" />
    </Mark>
  );
}

export function VolumeDown(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M3 8v4h3l4 3.5v-11L6 8H3Z" />
      <path d="M13.5 7.5a3.5 3.5 0 0 1 0 5" />
    </Mark>
  );
}

export function Copy(props: IconProps) {
  return (
    <Mark {...props}>
      <rect x="7" y="7" width="10" height="10" rx="2" />
      <path d="M13 4.5V4.5a1.5 1.5 0 0 0-1.5-1.5H5A2 2 0 0 0 3 5v6.5A1.5 1.5 0 0 0 4.5 13" />
    </Mark>
  );
}

export function Eye(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M2 10s3-5.5 8-5.5S18 10 18 10s-3 5.5-8 5.5S2 10 2 10Z" />
      <circle cx="10" cy="10" r="2.25" />
    </Mark>
  );
}

export function Bolt(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M11 2.5 4.5 11H10l-1 6.5L15.5 9H10l1-6.5Z" />
    </Mark>
  );
}

/** Four app icons on a home screen. */
export function Apps(props: IconProps) {
  return (
    <Mark {...props}>
      <rect x="3" y="3" width="5.75" height="5.75" rx="1.75" />
      <rect x="11.25" y="3" width="5.75" height="5.75" rx="1.75" />
      <rect x="3" y="11.25" width="5.75" height="5.75" rx="1.75" />
      <rect x="11.25" y="11.25" width="5.75" height="5.75" rx="1.75" />
    </Mark>
  );
}
