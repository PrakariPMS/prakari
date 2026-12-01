const MINUTE_MS = 60_000;
const ACTIVITY_EVENTS = ['keydown', 'pointerdown', 'pointermove'] as const;

export type IdleWatcher = {
  setMinutes(minutes: number): void;
  pause(): void;
  resume(): void;
  stop(): void;
};

export function watchIdle(initialMinutes: number, onIdle: () => void): IdleWatcher {
  let minutes = initialMinutes;
  let paused = false;
  let timer: ReturnType<typeof setTimeout> | null = null;

  function clear(): void {
    if (timer !== null) {
      clearTimeout(timer);
      timer = null;
    }
  }

  function arm(): void {
    clear();
    if (paused) return;
    timer = setTimeout(() => {
      timer = null;
      if (paused) return;
      paused = true;
      onIdle();
    }, minutes * MINUTE_MS);
  }

  function onActivity(): void {
    if (!paused) arm();
  }

  for (const event of ACTIVITY_EVENTS) {
    window.addEventListener(event, onActivity, { capture: true, passive: true });
  }
  arm();

  return {
    setMinutes(next: number) {
      minutes = next;
      if (!paused) arm();
    },
    pause() {
      paused = true;
      clear();
    },
    resume() {
      paused = false;
      arm();
    },
    stop() {
      paused = true;
      clear();
      for (const event of ACTIVITY_EVENTS) {
        window.removeEventListener(event, onActivity, { capture: true });
      }
    },
  };
}
