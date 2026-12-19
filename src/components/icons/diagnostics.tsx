import { type IconProps, Mark } from "./mark";

export function Logcat(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M5.5 2.5H13l3 3V16a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 4 16V4a1.5 1.5 0 0 1 1.5-1.5Z" />
      <path d="M7.5 7h5M7.5 10.5h5M7.5 14h3" />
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

export function Camera(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M6 5.5 7.5 3.5h5l1.5 2h2a1.5 1.5 0 0 1 1.5 1.5v7.5A1.5 1.5 0 0 1 16 16H4a1.5 1.5 0 0 1-1.5-1.5V7A1.5 1.5 0 0 1 4 5.5Z" />
      <circle cx="10" cy="10.5" r="3" />
    </Mark>
  );
}

export function Record(props: IconProps) {
  return (
    <Mark {...props}>
      <circle cx="10" cy="10" r="7" />
      <circle cx="10" cy="10" r="3.5" fill="currentColor" stroke="none" />
    </Mark>
  );
}
