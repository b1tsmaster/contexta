import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type { DownloadProgress, ExploreEvent, JobProgress, LlmStatus, UpdateInfo } from './types';

export interface KbChangedPayload {
  uris: string[];
}

export async function subscribeEvents(handlers: {
  onKbChanged?: (p: KbChangedPayload) => void;
  onRegistryChanged?: () => void;
  onInboxChanged?: () => void;
  onLlmStatus?: (s: LlmStatus) => void;
  onJobProgress?: (p: JobProgress) => void;
  onExploreEvent?: (ev: ExploreEvent) => void;
  onDownloadProgress?: (p: DownloadProgress) => void;
  onUpdaterStatus?: (info: UpdateInfo) => void;
  onUpdaterReady?: (info: UpdateInfo) => void;
}): Promise<UnlistenFn> {
  const unlisteners: UnlistenFn[] = [];
  if (handlers.onKbChanged) {
    unlisteners.push(
      await listen<KbChangedPayload>('kb://changed', (e) => handlers.onKbChanged?.(e.payload)),
    );
  }
  if (handlers.onRegistryChanged) {
    unlisteners.push(
      await listen('registry://changed', () => handlers.onRegistryChanged?.()),
    );
  }
  if (handlers.onInboxChanged) {
    unlisteners.push(await listen('inbox://changed', () => handlers.onInboxChanged?.()));
  }
  if (handlers.onLlmStatus) {
    unlisteners.push(
      await listen<LlmStatus>('llm://status', (e) => handlers.onLlmStatus?.(e.payload)),
    );
  }
  if (handlers.onJobProgress) {
    unlisteners.push(
      await listen<JobProgress>('job://progress', (e) => handlers.onJobProgress?.(e.payload)),
    );
  }
  if (handlers.onExploreEvent) {
    unlisteners.push(
      await listen<ExploreEvent>('explore://event', (e) => handlers.onExploreEvent?.(e.payload)),
    );
  }
  if (handlers.onDownloadProgress) {
    unlisteners.push(
      await listen<DownloadProgress>('download://progress', (e) =>
        handlers.onDownloadProgress?.(e.payload),
      ),
    );
  }
  if (handlers.onUpdaterStatus) {
    unlisteners.push(
      await listen<UpdateInfo>('updater://status', (e) =>
        handlers.onUpdaterStatus?.(e.payload),
      ),
    );
  }
  if (handlers.onUpdaterReady) {
    unlisteners.push(
      await listen<UpdateInfo>('updater://ready', (e) =>
        handlers.onUpdaterReady?.(e.payload),
      ),
    );
  }
  return () => {
    for (const u of unlisteners) u();
  };
}
