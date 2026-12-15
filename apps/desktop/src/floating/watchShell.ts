/**
 * Both windows receive full snapshots. Subscribe before the initial read,
 * and never let a late read undo a newer switch or screen-sharing choice.
 */
export function watchShell<T>(event: string, command: string, receive: (snapshot: T) => void): () => void {
  let live = true;
  let updated = false;
  let stop: (() => void) | undefined;
  void (async () => {
    const { listen } = await import("@tauri-apps/api/event");
    const { invoke } = await import("@tauri-apps/api/core");
    if (!live) return;
    const unlisten = await listen<T>(event, ({ payload }) => {
      updated = true;
      if (live) receive(payload);
    });
    if (!live) return unlisten();
    stop = unlisten;
    const first = await invoke<T>(command).catch(() => null);
    if (live && !updated && first !== null) receive(first);
  })();
  return () => {
    live = false;
    stop?.();
  };
}
