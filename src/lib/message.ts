/** Pull a sentence out of whatever `invoke` rejected with. */
export function messageOf(failure: unknown): string {
  if (typeof failure === "string") return failure;
  if (failure && typeof failure === "object" && "message" in failure) {
    const { message } = failure;
    if (typeof message === "string") return message;
  }
  return String(failure);
}
