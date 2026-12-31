export interface SaveSchedulerOptions {
  debounceMs?: number;
  onSave?: (path: string, content: string) => void | Promise<void>;
}

export interface SaveScheduler {
  getPath: () => string;
  setPath: (nextPath: string) => void;
  markDirtyAndSchedule: (readDoc: () => string) => void;
  flushSync: (readDoc: () => string) => void;
  flushAndWait: (readDoc: () => string) => Promise<void>;
  discardPending: () => void;
  isDirty: () => boolean;
}

/**
 * Path-bound debounced save scheduler with in-flight Promise tracking.
 *
 * Prevents two classic editor race conditions:
 * 1. Deleted-note resurrection (`discardPending()` cancels queued debounce without invoking `onSave`).
 * 2. Stale disk reads before Sync / AI / Vault switch (`flushAndWait()` flushes dirty text AND awaits
 *    all in-flight async IPC `onSave` Promises).
 */
export function createSaveScheduler(options: SaveSchedulerOptions): SaveScheduler {
  const debounceMs = options.debounceMs ?? 350;
  let currentPath = "";
  let timer: ReturnType<typeof setTimeout> | null = null;
  let dirty = false;
  const pendingSaves = new Set<Promise<void>>();

  function dispatchSave(boundPath: string, content: string) {
    if (!boundPath || !options.onSave) return;
    const maybePromise = options.onSave(boundPath, content);
    if (maybePromise && typeof (maybePromise as Promise<void>).then === "function") {
      const tracked = Promise.resolve(maybePromise)
        .catch(() => {
          // Upstream store reports error state
        })
        .finally(() => {
          pendingSaves.delete(tracked);
        });
      pendingSaves.add(tracked);
    }
  }

  function flushSync(readDoc: () => string) {
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
    if (!dirty) return;
    dirty = false;
    if (currentPath) {
      dispatchSave(currentPath, readDoc());
    }
  }

  return {
    getPath() {
      return currentPath;
    },
    setPath(nextPath: string) {
      currentPath = nextPath;
    },
    markDirtyAndSchedule(readDoc: () => string) {
      dirty = true;
      if (timer) clearTimeout(timer);
      const boundPath = currentPath;
      timer = setTimeout(() => {
        timer = null;
        if (!dirty || boundPath !== currentPath) return;
        dirty = false;
        dispatchSave(boundPath, readDoc());
      }, debounceMs);
    },
    flushSync,
    async flushAndWait(readDoc: () => string) {
      flushSync(readDoc);
      if (pendingSaves.size > 0) {
        await Promise.allSettled([...pendingSaves]);
      }
    },
    discardPending() {
      if (timer) {
        clearTimeout(timer);
        timer = null;
      }
      dirty = false;
    },
    isDirty() {
      return dirty || pendingSaves.size > 0;
    },
  };
}
