"use client";

import { CompatSurface } from "@/components/compat";
import { ConnectSurface } from "@/components/connect";
import { CreateSurface } from "@/components/create";
import { EcoSurface } from "@/components/eco";
import { EggsSurface } from "@/components/eggs";
import { ExtrasSurface } from "@/components/extras";
import { FleetSurface } from "@/components/fleet";
import { ImagesSurface } from "@/components/images";
import { AppsSurface } from "@/components/inspector/apps";
import { DeviceSurface } from "@/components/inspector/device";
import { OpsSurface } from "@/components/inspector/ops";
import { DeviceStateSurface } from "@/components/inspector/state";
import { IntegrationsSurface } from "@/components/integrations";
import { KeymapSurface } from "@/components/keymap";
import { MacrosSurface } from "@/components/macros";
import { PhonesSurface } from "@/components/phones";
import { RoutesSurface } from "@/components/routes";
import { SettingsSurface } from "@/components/settings";
import { VmStateSurface } from "@/components/vmstate";
import { WindowsSurface } from "@/components/windows";

/**
 * The mount point for every feature surface.
 *
 * Each surface registers what it contributes (a canvas pane, inspector
 * sections, palette commands, status slots) through the shell's registries, so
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
      <DeviceSurface />
      <DeviceStateSurface />
      <OpsSurface />
      <MacrosSurface />
      <AppsSurface />
      <CreateSurface />
      <FleetSurface />
      <ConnectSurface />
      <IntegrationsSurface />
      <ImagesSurface />
      <RoutesSurface />
      <SettingsSurface />
      <EggsSurface />
      <WindowsSurface />
      <KeymapSurface />
      <VmStateSurface />
      <EcoSurface />
      <ExtrasSurface />
    </>
  );
}
