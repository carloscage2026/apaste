/** Formats an unknown thrown value into a readable error string. */
export function toErrorMessage(err: unknown, fallback = "Unexpected error"): string {
  if (err instanceof Error) {
    return err.message || fallback;
  }
  if (typeof err === "string" && err.trim().length > 0) {
    return err;
  }
  return fallback;
}

/**
 * Safely parses JSON returned by the native engine without throwing.
 * Invokes `onError` and returns `null` if parsing fails or validation fails.
 */
export function parseJsonSafe<T>(
  raw: string,
  context: string,
  onError: (message: string) => void,
  validate?: (value: unknown) => value is T,
): T | null {
  try {
    const parsed: unknown = JSON.parse(raw);
    if (validate && !validate(parsed)) {
      onError(`${context}: unexpected payload shape`);
      return null;
    }
    return parsed as T;
  } catch (err) {
    onError(`${context}: invalid JSON (${toErrorMessage(err)})`);
    return null;
  }
}

/** Type guard verifying that a parsed value is a non-null plain record. */
export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
