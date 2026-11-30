import type { SafeAsset } from '../types/generated/SafeAsset';
import type { SseDonePayload } from '../types/generated/SseDonePayload';
import type { UploadStatusController } from '../types';

export interface UploadStatusHandlers {
  onAssetReady: (asset: SafeAsset) => void;
  onAssetErrored?: (assetId: string) => void;
  onDone?: (payload: SseDonePayload | null) => void;
}

function generateSessionToken(): string {
  if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
    return crypto.randomUUID();
  }
  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

/**
 * Session-scoped Server-Sent Events status watcher.
 *
 * Mints a session UUID attached to every upload POST (`?session=TOKEN`) and
 * opens a single long-lived EventSource as soon as the first upload succeeds so
 * freshly processed assets stream into the gallery immediately.
 */
export function startStatusStream(
  realKey: string,
  handlers: UploadStatusHandlers,
): UploadStatusController {
  const sessionToken = generateSessionToken();
  let uploadsDone = false;
  let closed = false;
  let es: EventSource | null = null;

  const closeStream = () => {
    closed = true;
    if (es) {
      es.close();
      es = null;
    }
  };

  const open = () => {
    if (es || closed) return;
    es = new EventSource(
      `/share/${realKey}/status/stream?session=${encodeURIComponent(sessionToken)}`,
    );

    es.addEventListener('ready', (ev) => {
      try {
        const asset: SafeAsset = JSON.parse((ev as MessageEvent).data);
        handlers.onAssetReady(asset);
      } catch (err) {
        console.error('SSE: failed to parse ready asset:', err);
      }
    });

    es.addEventListener('errored', (ev) => {
      const id = String((ev as MessageEvent).data || '');
      console.error(`SSE reported error for asset ${id}`);
      handlers.onAssetErrored?.(id);
    });

    es.addEventListener('done', (ev) => {
      let payload: SseDonePayload | null = null;
      try {
        payload = JSON.parse((ev as MessageEvent).data) as SseDonePayload;
        if (payload.pending && payload.pending.length > 0) {
          console.warn(`SSE stream ended with ${payload.pending.length} asset(s) still pending`);
        }
      } catch {
        // bare `done` fallback carries no JSON
      }
      closeStream();
      handlers.onDone?.(payload);
    });

    es.onerror = () => {
      console.error('SSE stream connection error');
      if (uploadsDone) {
        closeStream();
        handlers.onDone?.(null);
      }
    };
  };

  return {
    sessionToken,
    add: () => {
      open();
    },
    done: () => {
      uploadsDone = true;
      void fetch(
        `/share/${realKey}/upload/finish?session=${encodeURIComponent(sessionToken)}`,
        { method: 'POST', keepalive: true },
      ).catch(() => {
        /* best-effort; server wall-clock guard terminates the stream */
      });
      if (!es) {
        handlers.onDone?.({ resolved: 0, pending: [] });
      }
    },
    close: closeStream,
  };
}
