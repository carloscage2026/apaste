import { t } from "nsh/i18n";
import type { ClipType } from "../store";

type ClipTypeLabelKey =
  | "types.text"
  | "types.link"
  | "types.image"
  | "types.file"
  | "types.color"
  | "types.code"
  | "types.rich_text";

const CLIP_TYPE_LABEL_KEYS: Record<ClipType, ClipTypeLabelKey> = {
  text: "types.text",
  link: "types.link",
  image: "types.image",
  file: "types.file",
  color: "types.color",
  code: "types.code",
  rich_text: "types.rich_text",
};

/** Returns the localized display label for a {@link ClipType}. */
export function getClipTypeLabel(itemType: ClipType): string {
  return t(CLIP_TYPE_LABEL_KEYS[itemType]);
}

/** Extracts the terminal path component across POSIX and Windows path separators. */
export function basenameFromPath(filePath: string): string {
  const trimmed = filePath.trim();
  if (!trimmed) {
    return "";
  }
  const parts = trimmed.split(/[\\/]/).filter((part) => part.length > 0);
  return parts[parts.length - 1] ?? trimmed;
}

/** Formats byte counts into compact human-readable units. */
export function formatByteSize(bytes: number | null | undefined): string {
  if (bytes == null || !Number.isFinite(bytes) || bytes < 0) {
    return "0 B";
  }
  if (bytes < 1024) {
    return `${Math.trunc(bytes)} B`;
  }
  if (bytes < 1024 * 1024) {
    return `${(bytes / 1024).toFixed(1)} KB`;
  }
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/** Formats a Unix millisecond timestamp as a concise localized relative time label. */
export function formatRelativeTime(timestampMs: number, currentLocale: string): string {
  if (!Number.isFinite(timestampMs) || timestampMs <= 0) {
    return "";
  }
  const diffSec = Math.max(0, Math.floor((Date.now() - timestampMs) / 1000));
  const useIntlRtf =
    typeof Intl !== "undefined" && typeof Intl.RelativeTimeFormat === "function";

  const formatUnit = (value: number, unit: "second" | "minute" | "hour" | "day", shortUnit: string) => {
    if (useIntlRtf) {
      try {
        const rtf = new Intl.RelativeTimeFormat(currentLocale, {
          numeric: "auto",
          style: "narrow",
        });
        return rtf.format(-value, unit);
      } catch {
        // Fall through to compact unit fallback if locale/ICU rejects formatting.
      }
    }
    return value === 0 ? "0s" : `${value}${shortUnit}`;
  };

  if (diffSec < 60) {
    return formatUnit(0, "second", "s");
  }
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) {
    return formatUnit(diffMin, "minute", "m");
  }
  const diffHour = Math.floor(diffMin / 60);
  if (diffHour < 24) {
    return formatUnit(diffHour, "hour", "h");
  }
  const diffDay = Math.floor(diffHour / 24);
  return formatUnit(diffDay, "day", "d");
}

/** Formats a Unix millisecond timestamp for detailed inspection in Quick Preview. */
export function formatAbsoluteTime(timestampMs: number, currentLocale: string): string {
  if (!Number.isFinite(timestampMs) || timestampMs <= 0) {
    return "";
  }
  try {
    if (typeof Intl !== "undefined" && typeof Intl.DateTimeFormat === "function") {
      return new Intl.DateTimeFormat(currentLocale, {
        dateStyle: "medium",
        timeStyle: "short",
      }).format(new Date(timestampMs));
    }
  } catch {
    // Fall back to ISO string snippet if Intl.DateTimeFormat rejects locale options.
  }
  return new Date(timestampMs).toISOString().replace("T", " ").slice(0, 16);
}
