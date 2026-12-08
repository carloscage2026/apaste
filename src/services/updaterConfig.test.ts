import { describe, expect, test } from "nsh/test";
import config from "../../nsh.json";

describe("nsh.json updater configuration", () => {
  test("declares the beta channel that checkAppUpdate selects by name", () => {
    const updater = config.updater as {
      publicKey?: string;
      channels?: Record<string, string>;
    };

    // `checkAppUpdate` calls `checkForUpdate({ channel: "beta" })`; nsh rejects
    // any channel name the packaged `nsh.json` does not declare.
    const beta = updater.channels?.beta;
    expect(typeof beta).toBe("string");
    expect(beta?.startsWith("https://")).toBe(true);
    expect(beta?.endsWith("/latest.json")).toBe(true);

    // `channels` requires the manifest signing key.
    expect(typeof updater.publicKey).toBe("string");
  });
});
