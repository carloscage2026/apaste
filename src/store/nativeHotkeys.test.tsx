import { describe, expect, open, test } from "nsh/test";

/**
 * A stand-in for the native engine that behaves like the real one where it matters here:
 *
 * - Each call is logged when it arrives, but takes effect only after its own delay, as on a
 *   blocking thread that may start late. `slowNextCall(ms)` delays just the next call.
 * - Registering an id replaces its shortcut, and unregistering removes it only while it still
 *   holds that shortcut (`HotkeyRegistry::unregister`).
 * - A press is only reported for a hotkey the engine currently serves.
 */
function createEngine(options: { accept?: boolean } = {}) {
  const log: string[] = [];
  const served = new Map<string, string>();
  const fired: string[] = [];
  let accept = options.accept ?? true;
  let drainCalls = 0;
  let pendingDelayMs = 0;

  /** Takes the delay set for the next call, so only that call is slow. */
  const takeDelay = () => {
    const ms = pendingDelayMs;
    pendingDelayMs = 0;
    return ms > 0
      ? new Promise<void>((resolve) => setTimeout(resolve, ms))
      : Promise.resolve();
  };

  return {
    log,
    served,
    drainCalls: () => drainCalls,
    /** Simulates a press of the hotkey `id`; the hook ignores it unless the engine serves it. */
    fire: (id: string) => {
      if (served.has(id)) {
        fired.push(id);
      }
    },
    refuseRegistrations: () => {
      accept = false;
    },
    slowNextCall: (ms: number) => {
      pendingDelayMs = ms;
    },
    modules: {
      "apaste-native": {
        "APasteEngine.registerNativeHotkey": async (
          id: string,
          shortcut: string,
        ) => {
          log.push(`register:${id}:${shortcut}`);
          await takeDelay();
          if (accept) {
            served.set(id, shortcut);
          }
          return accept;
        },
        "APasteEngine.unregisterNativeHotkey": async (
          id: string,
          shortcut: string,
        ) => {
          log.push(`unregister:${id}:${shortcut}`);
          await takeDelay();
          if (served.get(id) !== shortcut) {
            return false;
          }
          served.delete(id);
          return true;
        },
        "APasteEngine.stopNativeHotkeys": async () => {
          log.push("stop");
          await takeDelay();
          const wasActive = served.size > 0;
          served.clear();
          return wasActive;
        },
        "APasteEngine.drainNativeHotkeyEvents": () => {
          drainCalls += 1;
          return JSON.stringify(fired.splice(0));
        },
      },
    },
  };
}

const callsLine = (app: { texts: () => string[] }) =>
  app.texts().find((line) => line.startsWith("Calls:")) ?? "";
const outcomesLine = (app: { texts: () => string[] }) =>
  app.texts().find((line) => line.startsWith("Outcomes:")) ?? "";

describe("src/store/nativeHotkeys against the real engine", () => {
  test("the engine exports every function the bridge calls and answers each registration", async () => {
    // No stand-in here: the bridge calls the compiled Rust module. A name that differs between
    // the two sides would not fail the type check at runtime, because the bridge guards each
    // call with `typeof`, and would silently turn every registration into "occupied".
    //
    // What the engine does with Win+V depends on the machine running the test: only Windows has
    // a hotkey hook, and there the call installs a real low-level keyboard hook in the test
    // process. So the test asserts what holds everywhere, and always stops the hook at the end.
    const app = await open("./nativeHotkeys.harness.tsx", {
      platform: "windows",
      width: 800,
      height: 600,
      locale: "en-US",
    });

    expect(app.texts()).toContain(
      "EngineApi: function,function,function,function",
    );

    try {
      // A shortcut without the Windows key is left to GlobalShortcut on every platform.
      await app.press("id:btn-reg-alt-shortcut");
      await app.waitUntil(() => outcomesLine(app).includes("reg-alt:false"));

      // Win+V is answered with a definite yes or no, never left pending.
      await app.press("id:btn-reg-hotkey-v");
      await app.waitUntil(() => /reg-v:(true|false)/.test(outcomesLine(app)));
    } finally {
      // Always release the hook, so a failed assertion cannot leave one installed.
      await app.press("id:btn-stop");
    }
    await app.waitUntil(() => outcomesLine(app).includes("stopped"));
  });
});

describe("src/store/nativeHotkeys native hotkey bridge", () => {
  test("runs the handler each time the engine reports a press, and stops polling after stop", async () => {
    const engine = createEngine();
    const app = await open("./nativeHotkeys.harness.tsx", {
      platform: "windows",
      width: 800,
      height: 600,
      locale: "en-US",
      modules: engine.modules,
    });

    // Nothing polls before a hotkey is registered.
    await app.wait(200);
    expect(engine.drainCalls()).toBe(0);

    await app.press("id:btn-reg-hotkey-v");
    await app.waitUntil(() => outcomesLine(app).includes("reg-v:true"));
    expect(engine.log).toEqual(["register:hotkey:win+v"]);

    engine.fire("hotkey");
    await app.waitUntil(() => callsLine(app).includes("v=1"));
    engine.fire("hotkey");
    await app.waitUntil(() => callsLine(app).includes("v=2"));

    // Stopping clears the handler and the poll timer, and tells the engine once.
    await app.press("id:btn-stop");
    await app.waitUntil(() => outcomesLine(app).includes("stopped"));
    expect(engine.log).toEqual(["register:hotkey:win+v", "stop"]);
    const drainsAtStop = engine.drainCalls();
    engine.fire("hotkey");
    await app.wait(300);
    expect(engine.drainCalls()).toBe(drainsAtStop);
    expect(callsLine(app)).toBe("Calls: v=2");
  });

  test("a refused registration keeps no handler and starts no polling", async () => {
    const engine = createEngine();
    engine.refuseRegistrations();
    const app = await open("./nativeHotkeys.harness.tsx", {
      platform: "windows",
      width: 800,
      height: 600,
      locale: "en-US",
      modules: engine.modules,
    });

    await app.press("id:btn-reg-hotkey-v");
    await app.waitUntil(() => outcomesLine(app).includes("reg-v:false"));
    engine.fire("hotkey");
    await app.wait(300);
    expect(engine.drainCalls()).toBe(0);
    expect(callsLine(app)).toBe("Calls: ");
  });

  test("a late unregister of the old shortcut leaves its replacement serving presses", async () => {
    const engine = createEngine();
    const app = await open("./nativeHotkeys.harness.tsx", {
      platform: "windows",
      width: 800,
      height: 600,
      locale: "en-US",
      modules: engine.modules,
    });

    await app.press("id:btn-reg-hotkey-v");
    await app.waitUntil(() => outcomesLine(app).includes("reg-v:true"));
    await app.press("id:btn-reg-hotkey-b");
    await app.waitUntil(() => outcomesLine(app).includes("reg-b:true"));
    // The settings change re-registers first; the old shortcut's unregister arrives afterwards.
    await app.press("id:btn-unreg-hotkey-v");
    await app.waitUntil(() => outcomesLine(app).includes("unreg-v"));

    engine.fire("hotkey");
    await app.waitUntil(() => callsLine(app).includes("b=1"));
    expect(callsLine(app)).not.toContain("v=");
  });

  test("a register right after an unregister of the same shortcut leaves the hotkey served, even when the first call is slow", async () => {
    const engine = createEngine();
    const app = await open("./nativeHotkeys.harness.tsx", {
      platform: "windows",
      width: 800,
      height: 600,
      locale: "en-US",
      modules: engine.modules,
    });

    await app.press("id:btn-reg-hotkey-v");
    await app.waitUntil(() => outcomesLine(app).includes("reg-v:true"));

    // Recording starts (unregister win+v) and ends at once (register win+v again) while the
    // engine is slow with the first call. If the late unregister took effect after the register,
    // it would remove the binding just registered and Win+V would stay dead until the next
    // settings change.
    //
    // This pins the outcome, not the mechanism: the headless runner already serves a stand-in
    // engine's calls one at a time, so it cannot tell whether the call queue in nativeHotkeys.ts
    // is what keeps them in order. On the real engine, calls run on blocking threads and can
    // overtake each other, which is what the queue is for.
    engine.slowNextCall(400);
    await app.press("id:btn-cycle-hotkey-v");
    await app.waitUntil(() => {
      const outcomes = outcomesLine(app);
      return outcomes.includes("unreg-v") && outcomes.endsWith("reg-v:true");
    });
    await app.wait(200);

    expect(engine.log).toEqual([
      "register:hotkey:win+v",
      "unregister:hotkey:win+v",
      "register:hotkey:win+v",
    ]);
    expect(engine.served.get("hotkey")).toBe("win+v");

    engine.fire("hotkey");
    await app.waitUntil(() => callsLine(app).includes("v=1"));
  });

  test("a throwing handler does not stop the other hotkeys from firing", async () => {
    const engine = createEngine();
    const app = await open("./nativeHotkeys.harness.tsx", {
      platform: "windows",
      width: 800,
      height: 600,
      locale: "en-US",
      modules: engine.modules,
    });

    await app.press("id:btn-reg-hotkey-v");
    await app.waitUntil(() => outcomesLine(app).includes("reg-v:true"));
    await app.press("id:btn-reg-stack-boom");
    await app.waitUntil(() => outcomesLine(app).includes("reg-boom:true"));

    // Both presses arrive in one poll; the stack handler throws before the drawer one runs last.
    engine.fire("stack_hotkey");
    engine.fire("hotkey");
    await app.waitUntil(
      () => callsLine(app).includes("boom=1") && callsLine(app).includes("v=1"),
    );
  });
});
