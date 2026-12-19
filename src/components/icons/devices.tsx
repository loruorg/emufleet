import { type IconProps, Mark } from "./mark";

/** A fleet of screens; open sides keep all three devices distinct. */
export function Fleet(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M6.5 5H4a1.5 1.5 0 0 0-1.5 1.5v7A1.5 1.5 0 0 0 4 15h2.5M13.5 5H16a1.5 1.5 0 0 1 1.5 1.5v7A1.5 1.5 0 0 1 16 15h-2.5" />
      <path d="M8 2.5h3l2.5 2.5v11a1.5 1.5 0 0 1-1.5 1.5H8a1.5 1.5 0 0 1-1.5-1.5V4A1.5 1.5 0 0 1 8 2.5Z" />
      <path d="M9.5 14.5h1" />
    </Mark>
  );
}

export function Clone(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M6.5 13.5H5A2 2 0 0 1 3 11.5V5a2 2 0 0 1 2-2h6.5a2 2 0 0 1 2 2v1.5" />
      <path d="M8.5 6.5h6l2.5 2.5v6a2 2 0 0 1-2 2H8.5a2 2 0 0 1-2-2V8.5a2 2 0 0 1 2-2Z" />
    </Mark>
  );
}

export function Snapshot(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M4.5 3h9l3 3v9a2 2 0 0 1-2 2h-10a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1Z" />
      <path d="M6.5 3v4h6V3M6.5 17v-5h7v5" />
    </Mark>
  );
}

export function Disk(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M4.5 3.5h9L17 7v7.5a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a1.5 1.5 0 0 1 1.5-1.5Z" />
      <path d="M3 11.5h14M6 14h3" />
      <circle cx="14" cy="14" r=".9" fill="currentColor" stroke="none" />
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

/** System images are installable disk layers, rather than landscape photos. */
export function Image(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="m10 2.5 7.5 4-7.5 4-7.5-4Z" />
      <path d="m2.5 10 7.5 4 7.5-4M2.5 13.5l7.5 4 7.5-4" />
    </Mark>
  );
}
