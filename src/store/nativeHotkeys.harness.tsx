import { mount, platform, signal, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { APasteEngine } from "apaste-native";
import { Button } from "../ui";
import {
  registerNativeHotkey,
  stopNativeHotkeys,
  unregisterNativeHotkey,
} from "./nativeHotkeys";

/**
 * Drives the native hotkey bridge from buttons and shows what happened as text, so the headless
 * test can press them against a stand-in engine and read the outcome.
 */
function NativeHotkeysHarness() {
  const handlerCalls = signal<Record<string, number>>({});
  const outcomes = signal<string[]>([]);

  const bump = (name: string) =>
    handlerCalls.update((prev) => ({ ...prev, [name]: (prev[name] ?? 0) + 1 }));
  const note = (line: string) => outcomes.update((prev) => [...prev, line]);

  const callsText = () =>
    Object.entries(handlerCalls())
      .map(([name, count]) => `${name}=${count}`)
      .join(",");

  return (
    <View class="gap-2">
      <Text testID="status-calls">{`Calls: ${callsText()}`}</Text>
      <Text testID="status-outcomes">{`Outcomes: ${outcomes().join(",")}`}</Text>

      <Button
        testID="btn-reg-hotkey-v"
        title="Register hotkey win+v"
        onPress={() =>
          void registerNativeHotkey("hotkey", "win+v", () => bump("v")).then(
            (ok) => note(`reg-v:${ok}`),
          )
        }
      />
      <Button
        testID="btn-reg-hotkey-b"
        title="Register hotkey win+b"
        onPress={() =>
          void registerNativeHotkey("hotkey", "win+b", () => bump("b")).then(
            (ok) => note(`reg-b:${ok}`),
          )
        }
      />
      <Button
        testID="btn-reg-stack-s"
        title="Register stack ctrl+win+s"
        onPress={() =>
          void registerNativeHotkey("stack_hotkey", "ctrl+win+s", () =>
            bump("s"),
          ).then((ok) => note(`reg-s:${ok}`))
        }
      />
      <Button
        testID="btn-reg-stack-boom"
        title="Register stack with a throwing handler"
        onPress={() =>
          void registerNativeHotkey("stack_hotkey", "ctrl+win+s", () => {
            bump("boom");
            throw new Error("handler failed");
          }).then((ok) => note(`reg-boom:${ok}`))
        }
      />
      <Button
        testID="btn-unreg-hotkey-v"
        title="Unregister hotkey win+v"
        onPress={() =>
          void unregisterNativeHotkey("hotkey", "win+v").then(() =>
            note("unreg-v"),
          )
        }
      />
      <Button
        testID="btn-cycle-hotkey-v"
        title="Unregister then register hotkey win+v at once"
        onPress={() => {
          // As App.tsx does when recording starts and ends: the cleanup of the old run and the
          // registration of the next one are issued in the same synchronous turn.
          void unregisterNativeHotkey("hotkey", "win+v").then(() =>
            note("unreg-v"),
          );
          void registerNativeHotkey("hotkey", "win+v", () => bump("v")).then(
            (ok) => note(`reg-v:${ok}`),
          );
        }}
      />
      <Button
        testID="btn-reg-alt-shortcut"
        title="Register alt+shift+v (no Windows key)"
        onPress={() =>
          void registerNativeHotkey("hotkey", "alt+shift+v", () =>
            bump("alt"),
          ).then((ok) => note(`reg-alt:${ok}`))
        }
      />
      <Text testID="status-engine-api">
        {`EngineApi: ${[
          "registerNativeHotkey",
          "unregisterNativeHotkey",
          "stopNativeHotkeys",
          "drainNativeHotkeyEvents",
        ]
          .map(
            (name) =>
              typeof (APasteEngine as unknown as Record<string, unknown>)[name],
          )
          .join(",")}`}
      </Text>
      <Button
        testID="btn-stop"
        title="Stop native hotkeys"
        onPress={() => void stopNativeHotkeys().then(() => note("stopped"))}
      />
    </View>
  );
}

mount(() =>
  platform.desktop ? (
    <Window
      id="main"
      title="aPaste Native Hotkeys Harness"
      defaultSize={{ width: 800, height: 600 }}
    >
      <NativeHotkeysHarness />
    </Window>
  ) : (
    <NativeHotkeysHarness />
  ),
);
