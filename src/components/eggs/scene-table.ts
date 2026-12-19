import { build } from "@/components/eggs/scenes/build";
import { honeycomb } from "@/components/eggs/scenes/honeycomb";
import { jellybean } from "@/components/eggs/scenes/jellybean";
import type { SceneDef } from "@/components/eggs/scenes/kit";
import { kitkat } from "@/components/eggs/scenes/kitkat";
import { konami } from "@/components/eggs/scenes/konami";
import { lollipop } from "@/components/eggs/scenes/lollipop";
import { marshmallow } from "@/components/eggs/scenes/marshmallow";
import { matrix } from "@/components/eggs/scenes/matrix";
import { oreo } from "@/components/eggs/scenes/oreo";
import { pie } from "@/components/eggs/scenes/pie";
import type { EggId } from "@/types/eggs";

/**
 * The eggs drawn on the character grid. Glyph gravity draws the page's own
 * glyphs instead, and the teapot plays only in a terminal.
 */
export const SCENES: Partial<Record<EggId, SceneDef>> = {
  build,
  konami,
  matrix,
  lollipop,
  kitkat,
  marshmallow,
  jellybean,
  honeycomb,
  pie,
  oreo,
};
