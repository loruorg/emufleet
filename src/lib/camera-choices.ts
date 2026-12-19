/**
 * The camera sources a device can pick, as select options. The virtual
 * scene is for the back camera only; a webcam is offered once per host
 * webcam, and a webcam that the AVD names but the host no longer has stays in
 * the list, so the select can show the value that is saved.
 */
import type { CameraSource, Facing, Webcam } from "@/types/extras";

/** One option: a string key for the select, and the source it stands for. */
export interface CameraChoice {
  key: string;
  source: CameraSource;
  /** The host's webcam name, for a webcam. */
  name: string | null;
}

export function sourceKey(source: CameraSource): string {
  return source.kind === "webcam" ? `webcam:${source.id}` : source.kind;
}

export function cameraChoices(
  facing: Facing,
  webcams: readonly Webcam[],
  current: CameraSource,
): CameraChoice[] {
  const fixed: CameraSource[] =
    facing === "back"
      ? [{ kind: "emulated" }, { kind: "virtualScene" }]
      : [{ kind: "emulated" }];
  const choices: CameraChoice[] = fixed.map((source) => ({
    key: sourceKey(source),
    source,
    name: null,
  }));
  for (const webcam of webcams) {
    choices.push({
      key: `webcam:${webcam.id}`,
      source: { kind: "webcam", id: webcam.id },
      name: webcam.name,
    });
  }
  if (
    current.kind === "webcam" &&
    !webcams.some((webcam) => webcam.id === current.id)
  ) {
    choices.push({ key: sourceKey(current), source: current, name: null });
  }
  choices.push({ key: "none", source: { kind: "none" }, name: null });
  return choices;
}
