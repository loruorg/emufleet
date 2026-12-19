/** The state needed to request cancellation without guessing its outcome. */
export interface CancellableDownload {
  attempt: number;
  terminal: boolean;
  cancelling: boolean;
  cancelError: string | null;
}

interface CancellationActions<Job extends CancellableDownload> {
  read: (pkg: string) => Job | undefined;
  write: (pkg: string, job: Job) => void;
  request: (pkg: string) => Promise<boolean>;
}

/**
 * A request is acknowledged immediately, but only the install itself can say
 * that it stopped. The attempt check prevents a late rejection from reaching
 * a new run of the same package.
 */
export async function requestDownloadCancellation<
  Job extends CancellableDownload,
>(pkg: string, actions: CancellationActions<Job>): Promise<void> {
  const started = actions.read(pkg);
  if (!started || started.terminal || started.cancelling) return;

  actions.write(pkg, { ...started, cancelling: true, cancelError: null });

  let accepted = false;
  let failure: string | null = null;
  try {
    accepted = await actions.request(pkg);
  } catch (error) {
    failure = String(error);
  }

  // Accepted means "the request was received", not "the work is cancelled".
  // The native terminal event clears the pending state in that case.
  if (accepted) return;
  const current = actions.read(pkg);
  if (!current || current.attempt !== started.attempt || current.terminal)
    return;
  actions.write(pkg, { ...current, cancelling: false, cancelError: failure });
}
