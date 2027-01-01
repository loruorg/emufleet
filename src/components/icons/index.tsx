import { Clone, Disk, Fleet, Image, Package, Snapshot } from "./devices";
import { Camera, Logcat, Record, Terminal } from "./diagnostics";
import { Gamepad, Link, Pause, Shake } from "./extras";
import {
  Check,
  Chevron,
  Close,
  Download,
  NewWindow,
  Plus,
  Search,
  Settings,
  Trash,
} from "./interface";
import { Play, Restart, Stop } from "./lifecycle";
import { Logo } from "./logo";
import type { IconProps } from "./mark";
import {
  Apps,
  Back,
  Bolt,
  Connect,
  Copy,
  Eye,
  Forward,
  Home,
  Overview,
  Power,
  Rotate,
  VolumeDown,
  VolumeUp,
} from "./phone";
import { Globe, PhonesMark } from "./phones";
import { Battery, Fold, Location, Network, Sensors } from "./simulation";

export { Clone, Disk, Fleet, Image, Package, Snapshot } from "./devices";
export { Camera, Logcat, Record, Terminal } from "./diagnostics";
export {
  ExitFullScreen,
  FullScreen,
  Link,
  Minimize,
  More,
  Pause,
  Pin,
  Shake,
} from "./extras";
export {
  Check,
  Chevron,
  Close,
  Download,
  Folder,
  NewWindow,
  Plus,
  Rename,
  Search,
  Settings,
  ThemeMark,
  Trash,
} from "./interface";
export { Play, Restart, Stop } from "./lifecycle";
// Keep the existing name available to surfaces registered outside this module.
export { Logo, Logo as Wordmark } from "./logo";
export type { IconProps } from "./mark";
export {
  Apps,
  Back,
  Bolt,
  Connect,
  Copy,
  DeviceBack,
  Eye,
  Forward,
  Home,
  Overview,
  Power,
  Rotate,
  VolumeDown,
  VolumeUp,
} from "./phone";
export { Globe, PhonesMark } from "./phones";
export { Battery, Fold, Location, Network, Sensors } from "./simulation";

export const ICONS = {
  wordmark: Logo,
  play: Play,
  stop: Stop,
  restart: Restart,
  apps: Apps,
  fleet: Fleet,
  phones: PhonesMark,
  globe: Globe,
  clone: Clone,
  snapshot: Snapshot,
  disk: Disk,
  package: Package,
  image: Image,
  logcat: Logcat,
  terminal: Terminal,
  camera: Camera,
  record: Record,
  location: Location,
  network: Network,
  battery: Battery,
  fold: Fold,
  sensors: Sensors,
  settings: Settings,
  search: Search,
  close: Close,
  check: Check,
  chevron: Chevron,
  plus: Plus,
  download: Download,
  trash: Trash,
  window: NewWindow,
  connect: Connect,
  back: Back,
  forward: Forward,
  power: Power,
  rotate: Rotate,
  home: Home,
  overview: Overview,
  volumeUp: VolumeUp,
  volumeDown: VolumeDown,
  copy: Copy,
  eye: Eye,
  bolt: Bolt,
  pause: Pause,
  shake: Shake,
  gamepad: Gamepad,
  link: Link,
} as const;

export type IconName = keyof typeof ICONS;

export function Icon({ name, ...props }: IconProps & { name: IconName }) {
  const Component = ICONS[name];
  return <Component {...props} />;
}
