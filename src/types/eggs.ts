/** The dessert codenames that have a scene. */
export type DessertId =
  | "lollipop"
  | "kitkat"
  | "marshmallow"
  | "jellybean"
  | "honeycomb"
  | "pie"
  | "oreo";

/** Every easter egg the app can see a user find. */
export type EggId =
  "build" | "konami" | "gravity" | "matrix" | "teapot" | DessertId;
