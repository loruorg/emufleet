/** The stack screens of phones. Each takes the phone as `id`. */
export const PHONE_SCREENS = {
  /** No `id`: it makes one. */
  new: "phones.new",
  phone: "phones.phone",
  place: "phones.place",
  battery: "phones.battery",
  internet: "phones.internet",
  region: "phones.region",
  /** With `what`: `country`, `language`, `zone` or `operator`. */
  choose: "phones.choose",
  files: "phones.files",
  camera: "phones.camera",
  /** With `kind`: a list that the phone has saved. */
  records: "phones.records",
  values: "phones.values",
  /** With `group`. */
  group: "phones.group",
} as const;
