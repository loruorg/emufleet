import { type IconProps, Mark } from "./mark";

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

export function Fold(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M5 3h9l2.5 2.5V15a2 2 0 0 1-2 2H5a1.5 1.5 0 0 1-1.5-1.5v-11A1.5 1.5 0 0 1 5 3Z" />
      <path d="M10 3v14" />
    </Mark>
  );
}

export function Sensors(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M5 4.5a7.4 7.4 0 0 0 0 11M15 4.5a7.4 7.4 0 0 1 0 11M7.5 7a4 4 0 0 0 0 6M12.5 7a4 4 0 0 1 0 6" />
      <circle cx="10" cy="10" r="1.4" fill="currentColor" stroke="none" />
    </Mark>
  );
}
