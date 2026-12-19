import type { Ledger } from "@/components/images/library-store";

/**
 * The licence a download still needs accepted, or null when it may start.
 * While the ledger is not read, nothing is held back here: the backend
 * refuses a download whose licence is not accepted.
 */
export function licenceNeeded(
  licenseId: string | null,
  ledger: Ledger,
): string | null {
  if (!licenseId || ledger.state !== "ready") return null;
  const row = ledger.licences.find((licence) => licence.id === licenseId);
  return row && !row.accepted ? row.id : null;
}
