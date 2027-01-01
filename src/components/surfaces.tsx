"use client";

import { CompatSurface } from "@/components/compat";
import { ConnectSurface } from "@/components/connect";
import { EggsSurface } from "@/components/eggs";
import { IntegrationsSurface } from "@/components/integrations";
import { PhonesSurface } from "@/components/phones";
import { RoutesSurface } from "@/components/routes";
import { SettingsSurface } from "@/components/settings";

/**
 * The mount point for every feature surface.
 *
 * Each surface registers what it contributes (a tab, screens, palette
 * commands, status slots) through the shell's registries, so
 * nothing here does more than make sure the surface is mounted. Adding one is a
 * single line, which is what keeps parallel work on different surfaces out of
 * each other's files.
 *
 * Every one of them is the same shape: a component taking no props that renders
 * nothing. They sit outside the shell frame on purpose, because registration
 * must survive a pane never having been opened.
 */
export function Surfaces() {
  return (
    <>
      <CompatSurface />
      <PhonesSurface />
      <ConnectSurface />
      <IntegrationsSurface />
      <RoutesSurface />
      <SettingsSurface />
      <EggsSurface />
    </>
  );
}
