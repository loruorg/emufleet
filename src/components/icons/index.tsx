import {
  Battery,
  Image,
  Location,
  Network,
  Package,
  Play,
  Stop,
  Terminal,
} from "./actions";
import { Plus, Settings } from "./interface";
import type { IconProps } from "./mark";
import { Connect, Eye } from "./phone";
import { Globe, PhonesMark } from "./phones";

export {
  Battery,
  Clone,
  Location,
  Minimize,
  Network,
  Package,
  Pause,
  Play,
  Restart,
  Stop,
  Terminal,
} from "./actions";
export {
  Check,
  Chevron,
  Close,
  Download,
  Folder,
  Plus,
  Rename,
  Search,
  Settings,
  Trash,
} from "./interface";
export { Logo } from "./logo";
export type { IconProps } from "./mark";
export { Apps, Back, Bolt, Connect, Copy, Eye } from "./phone";
export { PhonesMark } from "./phones";

/** The icons that a command or a message names by a word. */
const ICONS = {
  battery: Battery,
  connect: Connect,
  eye: Eye,
  globe: Globe,
  image: Image,
  location: Location,
  network: Network,
  package: Package,
  phones: PhonesMark,
  play: Play,
  plus: Plus,
  settings: Settings,
  stop: Stop,
  terminal: Terminal,
} as const;

export type IconName = keyof typeof ICONS;

export function Icon({ name, ...props }: IconProps & { name: IconName }) {
  const Component = ICONS[name];
  return <Component {...props} />;
}
