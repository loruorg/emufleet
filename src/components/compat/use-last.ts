"use client";

import { useRef } from "react";

/** The last value that was there, for a sheet that still slides away. */
export function useLast<T>(value: T | null): T | null {
  const last = useRef<T | null>(value);
  if (value !== null) last.current = value;
  return value ?? last.current;
}
