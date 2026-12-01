import { useState, useRef, useCallback } from 'react';
import type { SafeAsset } from '../types/generated/SafeAsset';

/** Max items fetched into memory for mobile Web Share (`navigator.share({ files })`). */
export const MOBILE_SHARE_MAX_ITEMS = 20;

/** Cap total in-memory payload (150 MiB) to avoid crashing mobile Safari/WebView tabs. */
const MAX_SHARE_TOTAL_BYTES = 150 * 1024 * 1024;
const FETCH_CONCURRENCY = 3;

export type MobileSaveState =
  | { phase: 'idle' }
  | { phase: 'preparing'; completed: number; total: number }
  | { phase: 'ready'; files: File[]; assets: SafeAsset[]; shareError?: string }
  | { phase: 'too_large'; assets: SafeAsset[]; reason: string }
  | { phase: 'error'; assets: SafeAsset[]; message: string };

function extensionForMime(mime: string, isVideo: boolean): string {
  const lower = mime.split(';')[0].trim().toLowerCase();
  switch (lower) {
    case 'image/jpeg':
    case 'image/jpg':
      return 'jpg';
    case 'image/png':
      return 'png';
    case 'image/webp':
      return 'webp';
    case 'image/heic':
      return 'heic';
    case 'image/heif':
      return 'heif';
    case 'image/gif':
      return 'gif';
    case 'image/avif':
      return 'avif';
    case 'video/mp4':
      return 'mp4';
    case 'video/quicktime':
      return 'mov';
    case 'video/webm':
      return 'webm';
    default:
      return isVideo ? 'mp4' : 'jpg';
  }
}

function filenameFromDisposition(header: string | null): string | null {
  if (!header) return null;
  // Prefer RFC 5987 filename*=UTF-8''...
  const starMatch = /filename\*\s*=\s*UTF-8''([^;\s]+)/i.exec(header);
  if (starMatch?.[1]) {
    try {
      return decodeURIComponent(starMatch[1]);
    } catch {
      /* ignore malformed encoding */
    }
  }
  const plainMatch = /filename\s*=\s*"([^"]+)"|filename\s*=\s*([^;\s]+)/i.exec(header);
  const raw = plainMatch?.[1] ?? plainMatch?.[2];
  return raw ? raw.trim() : null;
}

/**
 * Two-step mobile "Save to Photos" workflow backed by `navigator.share({ files })`:
 *
 * Step 1: Fetch selected originals into `File[]` with progress & memory cap.
 * Step 2: Present a tap target ("Save N Photos") that invokes `navigator.share({ files })`
 *         SYNCHRONOUSLY inside the user tap handler, preserving transient user
 *         activation across both iOS Safari and iOS WKWebView (Messenger/FB/IG).
 */
export function useMobileSave(realKey: string) {
  const [state, setState] = useState<MobileSaveState>({ phase: 'idle' });
  const abortRef = useRef<AbortController | null>(null);

  const close = useCallback(() => {
    abortRef.current?.abort();
    abortRef.current = null;
    setState({ phase: 'idle' });
  }, []);

  const startSave = useCallback(
    async (assets: SafeAsset[]) => {
      if (assets.length === 0) return;

      abortRef.current?.abort();
      const controller = new AbortController();
      abortRef.current = controller;

      const total = assets.length;
      setState({ phase: 'preparing', completed: 0, total });

      const results: (File | null)[] = new Array(total).fill(null);
      let nextIdx = 0;
      let completed = 0;
      let totalBytes = 0;
      let tooLarge = false;
      let fetchFailed = false;

      const worker = async () => {
        while (!controller.signal.aborted && !tooLarge) {
          const i = nextIdx++;
          if (i >= total) break;
          const asset = assets[i];
          const url =
            asset.downloadUrl ||
            `/share/photo/${encodeURIComponent(realKey)}/${encodeURIComponent(asset.id)}/original`;

          try {
            const res = await fetch(url, { signal: controller.signal });
            if (!res.ok) {
              fetchFailed = true;
              continue;
            }
            const cl = Number(res.headers.get('content-length') || 0);
            if (cl > 0 && totalBytes + cl > MAX_SHARE_TOTAL_BYTES) {
              tooLarge = true;
              controller.abort();
              break;
            }
            const blob = await res.blob();
            totalBytes += blob.size;
            if (totalBytes > MAX_SHARE_TOTAL_BYTES) {
              tooLarge = true;
              controller.abort();
              break;
            }

            const isVideo = asset.type === 'VIDEO';
            const mime =
              (res.headers.get('content-type') || asset.originalMimeType || '')
                .split(';')[0]
                .trim() || (isVideo ? 'video/mp4' : 'image/jpeg');
            const dispName = filenameFromDisposition(res.headers.get('content-disposition'));
            const fallbackName = `${asset.id.slice(0, 8)}.${extensionForMime(mime, isVideo)}`;
            const filename = dispName || asset.originalFileName || fallbackName;

            results[i] = new File([blob], filename, { type: mime });
            completed++;
            if (!controller.signal.aborted) {
              setState({ phase: 'preparing', completed, total });
            }
          } catch (err) {
            if (err instanceof DOMException && err.name === 'AbortError') {
              break;
            }
            fetchFailed = true;
          }
        }
      };

      const workerCount = Math.min(FETCH_CONCURRENCY, total);
      await Promise.all(Array.from({ length: workerCount }, () => worker()));

      if (tooLarge) {
        abortRef.current = null;
        setState({
          phase: 'too_large',
          assets,
          reason: 'These files are too large to share directly to Photos at once.',
        });
        return;
      }

      if (controller.signal.aborted) {
        return;
      }

      abortRef.current = null;
      const files = results.filter((f): f is File => f !== null);
      if (files.length === 0) {
        setState({
          phase: 'error',
          assets,
          message: fetchFailed
            ? 'Failed to fetch the selected files. Please try again.'
            : 'No files could be prepared.',
        });
        return;
      }

      try {
        if (!navigator.canShare || !navigator.canShare({ files })) {
          setState({
            phase: 'too_large',
            assets,
            reason: 'Your browser cannot share this combination of files directly to Photos.',
          });
          return;
        }
      } catch {
        setState({
          phase: 'too_large',
          assets,
          reason: 'Direct Save to Photos is not available for these files in this browser.',
        });
        return;
      }

      setState({ phase: 'ready', files, assets });
    },
    [realKey],
  );

  /**
   * MUST be called synchronously from a click/tap handler so iOS Safari and
   * iOS WKWebView preserve transient user activation.
   */
  const triggerNativeShare = useCallback(async () => {
    if (state.phase !== 'ready') return false;
    try {
      await navigator.share({ files: state.files });
      setState({ phase: 'idle' });
      return true;
    } catch (err) {
      if (err instanceof DOMException && err.name === 'AbortError') {
        // User dismissed the iOS Share Sheet; keep ready modal open so they can retry or close.
        return false;
      }
      const message =
        err instanceof Error && err.message
          ? err.message
          : 'Could not open the share sheet in this browser.';
      setState((prev) =>
        prev.phase === 'ready' ? { ...prev, shareError: message } : prev,
      );
      return false;
    }
  }, [state]);

  return {
    state,
    startSave,
    triggerNativeShare,
    close,
  };
}
