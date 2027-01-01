/** Pure rules for the files of a phone. */

import type { PhoneFile } from "@/types/phones";

const PICTURES = new Set([
  "jpg",
  "jpeg",
  "png",
  "webp",
  "gif",
  "heic",
  "heif",
  "bmp",
  "dng",
  "mp4",
  "mov",
  "webm",
  "3gp",
  "mkv",
]);

const PHOTOS = "/sdcard/DCIM/Camera";
const DOWNLOADS = "/sdcard/Download";

export const fileName = (path: string) =>
  path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;

export function isPicture(path: string): boolean {
  return PICTURES.has((path.split(".").at(-1) ?? "").toLowerCase());
}

/** A picture or film in the folders that a gallery reads. */
export function isPhoto(file: PhoneFile): boolean {
  return (
    !file.is_missing &&
    isPicture(file.path) &&
    /^\/(sdcard|storage\/emulated\/0)\/(DCIM|Pictures|Movies)\//.test(file.path)
  );
}

/** `photo.jpg`, then `photo (2).jpg`, as a phone does it. */
function freePath(folder: string, name: string, taken: ReadonlySet<string>) {
  const dot = name.lastIndexOf(".");
  const [stem, ending] =
    dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
  let path = `${folder}/${name}`;
  for (let count = 2; taken.has(path); count += 1)
    path = `${folder}/${stem} (${count})${ending}`;
  return path;
}

/** Files of this computer on the phone: pictures as photos, others as downloads. */
export function withAdded(
  files: readonly PhoneFile[],
  sources: readonly string[],
  now: number,
): PhoneFile[] {
  const next = [...files];
  const taken = new Set(files.map((file) => file.path));
  for (const source of sources) {
    const path = freePath(
      isPicture(source) ? PHOTOS : DOWNLOADS,
      fileName(source),
      taken,
    );
    taken.add(path);
    next.push({ path, file: source, modified_at: now });
  }
  return next;
}

/** What is wrong with a path of a phone, or null. */
export function pathProblem(
  path: string,
  others: readonly PhoneFile[],
): "start" | "folder" | "taken" | null {
  if (!path.startsWith("/")) return "start";
  if (path.endsWith("/") || path.split("/").includes("..")) return "folder";
  if (others.some((file) => file.path === path)) return "taken";
  return null;
}
