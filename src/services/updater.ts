import { locale, openUrl } from "nsh";
import {
  checkForUpdate,
  downloadUpdate,
  installAndRestart,
  installOnQuit,
} from "nsh/updater";
import type { UpdateCheckOptions } from "nsh/updater";
import { appSettings, setUpdateState, updateState } from "../store";
import type { UpdateChannel } from "../store";

function formatUpdaterError(err: unknown, fallback: string): string {
  if (err instanceof Error && err.message.trim().length > 0) {
    return err.message;
  }
  if (typeof err === "string" && err.trim().length > 0) {
    return err;
  }
  return fallback;
}

/**
 * Checks for an application update using `nsh/updater` on the specified or configured
 * release channel (`"stable"` uses the default feed; `"beta"` selects the `"beta"` channel)
 * and updates reactive {@link updateState}.
 */
export async function checkAppUpdate(channel?: UpdateChannel): Promise<void> {
  const currentStatus = updateState().status;
  if (currentStatus === "checking" || currentStatus === "downloading") {
    return;
  }

  const targetChannel = channel ?? appSettings().update_channel;
  setUpdateState({
    status: "checking",
    progress: null,
    error: null,
  });

  try {
    const currentLocale = locale();
    const options: UpdateCheckOptions =
      targetChannel === "beta"
        ? { channel: "beta", locale: currentLocale }
        : { locale: currentLocale };

    const update = await checkForUpdate(options);
    if (!update) {
      setUpdateState({
        status: "upToDate",
        version: null,
        notes: null,
        progress: null,
        error: null,
        canInstall: false,
        url: null,
      });
      return;
    }

    setUpdateState({
      status: "available",
      version: update.version,
      notes: update.notes ?? null,
      progress: null,
      error: null,
      canInstall: update.canInstall,
      url: update.url ?? null,
    });
  } catch (err) {
    setUpdateState({
      status: "error",
      progress: null,
      error: formatUpdaterError(err, "Failed to check for updates"),
    });
  }
}

/**
 * Downloads the update discovered by the latest {@link checkAppUpdate} call,
 * tracking normalized progress (`0..1`) and transitioning {@link updateState} to `"ready"`.
 */
export async function downloadAppUpdate(): Promise<void> {
  if (updateState().status === "downloading") {
    return;
  }

  setUpdateState({
    status: "downloading",
    progress: 0,
    error: null,
  });

  try {
    await downloadUpdate((progress) => {
      if (
        typeof progress.total === "number" &&
        progress.total > 0 &&
        Number.isFinite(progress.received)
      ) {
        const ratio = Math.max(0, Math.min(1, progress.received / progress.total));
        setUpdateState({ progress: ratio });
      }
    });

    setUpdateState({
      status: "ready",
      progress: 1,
      error: null,
    });
  } catch (err) {
    setUpdateState({
      status: "error",
      error: formatUpdaterError(err, "Failed to download update"),
    });
  }
}

/**
 * Replaces the installed application with the downloaded update and restarts immediately.
 */
export async function applyUpdateNow(): Promise<void> {
  try {
    await installAndRestart();
  } catch (err) {
    setUpdateState({
      status: "error",
      error: formatUpdaterError(err, "Failed to install update"),
    });
  }
}

/**
 * Stages the downloaded update to be installed automatically when the application quits.
 */
export async function applyUpdateOnQuit(): Promise<void> {
  try {
    await installOnQuit();
    setUpdateState({ error: null });
  } catch (err) {
    setUpdateState({
      status: "error",
      error: formatUpdaterError(err, "Failed to schedule update on quit"),
    });
  }
}

/**
 * Opens the external release download URL via `openUrl` when in-app installation
 * is unavailable (`canInstall === false`).
 */
export async function openReleasePage(): Promise<void> {
  const url = updateState().url;
  if (!url) {
    return;
  }

  try {
    await openUrl(url);
  } catch (err) {
    setUpdateState({
      status: "error",
      error: formatUpdaterError(err, "Failed to open release page"),
    });
  }
}
