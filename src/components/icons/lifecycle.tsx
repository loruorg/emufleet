import { type IconProps, Mark } from "./mark";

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
