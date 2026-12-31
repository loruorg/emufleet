import { type IconProps, Mark } from "./mark";

export function Settings(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M3 6h3M10 6h7M3 14h7M14 14h3" />
      <rect x="6" y="3.5" width="4" height="5" rx="1" />
      <rect x="10" y="11.5" width="4" height="5" rx="1" />
    </Mark>
  );
}

export function Search(props: IconProps) {
  return (
    <Mark {...props}>
      <circle cx="8.5" cy="8.5" r="5.5" />
      <path d="m12.5 12.5 4.5 4.5" />
    </Mark>
  );
}

export function Close(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="m5 5 10 10M15 5 5 15" />
    </Mark>
  );
}

export function Check(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="m4 10 4 4 8-8" />
    </Mark>
  );
}

/** A folder: open a place on the computer. */
export function Folder(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M3 6.5A1.5 1.5 0 0 1 4.5 5h3.2l1.6 1.8h6.2A1.5 1.5 0 0 1 17 8.3v6.2a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 3 14.5Z" />
    </Mark>
  );
}

/** A window with an arrow out of its corner: open in its own window. */
export function NewWindow(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M9 4H5.5A1.5 1.5 0 0 0 4 5.5v9A1.5 1.5 0 0 0 5.5 16h9a1.5 1.5 0 0 0 1.5-1.5V11" />
      <path d="M12 4h4v4M16 4l-6 6" />
    </Mark>
  );
}

export function Chevron(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="m5.5 8 4.5 4.5L14.5 8" />
    </Mark>
  );
}

export function Plus(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M10 4v12M4 10h12" />
    </Mark>
  );
}

export function Download(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M10 2.5V12m-3.5-3.5L10 12l3.5-3.5M3.5 12v3.5A1.5 1.5 0 0 0 5 17h10a1.5 1.5 0 0 0 1.5-1.5V12" />
    </Mark>
  );
}

export function Trash(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M3.5 5.5h13M7 5.5v-2h6v2M5 5.5l.6 10A1.5 1.5 0 0 0 7.1 17h5.8a1.5 1.5 0 0 0 1.5-1.5l.6-10M8 8.5v5M12 8.5v5" />
    </Mark>
  );
}

/** A pencil: change a name. */
export function Rename(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M12.6 4.4 15.6 7.4 7.4 15.6l-3.9.9.9-3.9ZM10.8 6.2l3 3" />
    </Mark>
  );
}

/** One aperture, with an empty, full or half fill to distinguish themes. */
export function ThemeMark({
  state,
  ...props
}: IconProps & { state: "light" | "dark" | "system" }) {
  return (
    <Mark {...props}>
      <circle cx="10" cy="10" r="6.5" />
      {state === "dark" ? (
        <circle cx="10" cy="10" r="4" fill="currentColor" stroke="none" />
      ) : state === "system" ? (
        <path
          d="M10 3.5a6.5 6.5 0 0 1 0 13Z"
          fill="currentColor"
          stroke="none"
        />
      ) : null}
    </Mark>
  );
}
