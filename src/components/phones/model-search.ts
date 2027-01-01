/** Pure rules for the catalog of models. */

import type { PhoneModel } from "@/types/phones";

/** In the order of the catalog: the makers that most people look for first. */
export function makersOf(models: readonly PhoneModel[]): string[] {
  return [...new Set(models.map((model) => model.maker))];
}

/** Every word has to be somewhere in the model: `s24 ultra`, `xiaomi 2024`. */
export function findModels(
  models: readonly PhoneModel[],
  text: string,
  maker: string | null,
): { maker: string; models: PhoneModel[] }[] {
  const words = text.toLowerCase().split(/\s+/).filter(Boolean);
  const groups = new Map<string, PhoneModel[]>();
  for (const model of models) {
    if (maker && model.maker !== maker) continue;
    const all =
      `${model.maker} ${model.name} ${model.id} ${model.year} ${model.processor}`.toLowerCase();
    if (!words.every((word) => all.includes(word))) continue;
    groups.set(model.maker, [...(groups.get(model.maker) ?? []), model]);
  }
  return [...groups].map(([name, group]) => ({ maker: name, models: group }));
}
