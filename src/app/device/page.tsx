"use client";

import { DeviceWindow } from "@/components/windows/device-window";
import "@/styles/device-page.css";

/** One device in its own window. The window's label names the device. */
export default function DevicePage() {
  return <DeviceWindow />;
}
