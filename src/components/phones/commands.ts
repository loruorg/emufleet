import type { TFunction } from "i18next";

import type { CommandEntry } from "@/components/command-palette/registry";
import { PHONE_SCREENS } from "@/components/phones/screens";
import { choosePhone, readShownPhone } from "@/hooks/use-phones";
import type { Phone } from "@/types/phones";

/** The settings of the shown phone that somebody looks for by name. */
const SETTINGS = [
  ["place", "location"],
  ["battery", "battery"],
  ["internet", "network"],
  ["region", "globe"],
  ["files", "image"],
  ["values", "eye"],
] as const;

/** Show a phone, make one, and go to a setting of the one that is shown. */
export function phoneCommands(
  t: TFunction,
  phones: readonly Phone[],
): CommandEntry[] {
  return [
    ...phones.map(
      (phone, index): CommandEntry => ({
        id: `phones.show.${phone.id}`,
        group: "phones",
        icon: "phones",
        order: index,
        title: t("phones.commands.show", { name: phone.name }),
        keywords: [phone.device.identity.model],
        run: (ctx) => {
          ctx.close();
          choosePhone(phone.id);
          ctx.setPane("apps");
        },
      }),
    ),
    {
      id: "phones.new",
      group: "phones",
      icon: "plus",
      order: 900,
      title: t("phones.new.action"),
      keywords: t("phones.commands.newKeywords").split(" "),
      run: (ctx) => {
        ctx.close();
        ctx.show("phones", PHONE_SCREENS.new);
      },
    },
    ...SETTINGS.map(
      ([screen, icon], index): CommandEntry => ({
        id: `phones.${screen}`,
        group: "phones",
        icon,
        order: 910 + index,
        title: t(`phones.${screen}.title`),
        keywords: t(`phones.commands.${screen}`).split(" "),
        enabled: () => readShownPhone() !== null,
        run: (ctx) => {
          ctx.close();
          const phone = readShownPhone();
          if (phone)
            ctx.show("phones", PHONE_SCREENS[screen], { id: phone.id });
        },
      }),
    ),
  ];
}
