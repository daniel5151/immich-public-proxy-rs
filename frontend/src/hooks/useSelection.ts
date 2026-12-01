import { useState, useRef, useEffect, useCallback } from 'react';
import type { SafeAsset } from '../types/generated/SafeAsset';
import type { DownloadTicketResponse } from '../types/generated/DownloadTicketResponse';

/**
 * Up to this many UUIDs (~1.5 KiB) fit comfortably in a direct GET query string,
 * letting iOS Safari and mobile WebViews handle the tap as a native `<a href>`
 * download with zero JS indirection. Larger selections mint a short-lived
 * server-side ticket via POST and immediately navigate to the GET ticket URL.
 */
export const MAX_DIRECT_GET_IDS = 40;

export function buildDirectDownloadUrl(realKey: string, ids: string[]): string | null {
  if (ids.length === 0 || ids.length > MAX_DIRECT_GET_IDS) return null;
  return `/share/${encodeURIComponent(realKey)}/download?asset_ids=${encodeURIComponent(ids.join(','))}`;
}

export async function triggerAssetIdsDownload(realKey: string, ids: string[]): Promise<void> {
  if (ids.length === 0) return;

  const directUrl = buildDirectDownloadUrl(realKey, ids);
  if (directUrl) {
    window.location.assign(directUrl);
    return;
  }

  // Large selection (> 40 assets): mint a 60s ticket via POST (matches Nginx's
  // 512k /download location) then trigger a pure GET download (iOS Safari safe).
  const body = new URLSearchParams({ asset_ids: ids.join(',') });
  const res = await fetch(`/share/${encodeURIComponent(realKey)}/download?ticket=1`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
    body,
  });
  if (!res.ok) {
    throw new Error(`Download preparation failed (${res.status})`);
  }
  const data: DownloadTicketResponse = await res.json();
  window.location.assign(
    `/share/${encodeURIComponent(realKey)}/download?ticket=${encodeURIComponent(data.ticket)}`,
  );
}

/**
 * Multi-select state for gallery tiles (only active when downloads are enabled).
 */
export function useSelection(
  filteredAssets: SafeAsset[],
  realKey: string,
  allowDownload: boolean,
) {
  const [selectedAssets, setSelectedAssets] = useState<Set<string>>(new Set());
  const lastSelectedIndexRef = useRef<number | null>(null);

  useEffect(() => {
    if (allowDownload && selectedAssets.size > 0) {
      document.body.classList.add('selection-mode');
    } else {
      document.body.classList.remove('selection-mode');
    }
    return () => document.body.classList.remove('selection-mode');
  }, [allowDownload, selectedAssets.size]);

  const onToggleAsset = useCallback(
    (id: string, index?: number, shiftKey?: boolean) => {
      if (!allowDownload) return;
      const anchorIndex = lastSelectedIndexRef.current;
      setSelectedAssets((prev) => {
        const next = new Set(prev);
        if (shiftKey && index != null && anchorIndex != null) {
          const start = Math.min(anchorIndex, index);
          const end = Math.max(anchorIndex, index);
          for (let i = start; i <= end; i++) {
            if (i < filteredAssets.length) {
              next.add(filteredAssets[i].id);
            }
          }
        } else if (next.has(id)) {
          next.delete(id);
        } else {
          next.add(id);
        }
        return next;
      });
      if (index != null) {
        lastSelectedIndexRef.current = index;
      }
    },
    [allowDownload, filteredAssets],
  );

  const getGroupSelectionStatus = useCallback(
    (groupItems: { asset: SafeAsset }[]) => {
      return groupItems.every((item) => selectedAssets.has(item.asset.id));
    },
    [selectedAssets],
  );

  const onToggleGroup = useCallback(
    (groupItems: { asset: SafeAsset }[]) => {
      if (!allowDownload) return;
      setSelectedAssets((prev) => {
        const next = new Set(prev);
        const allSelected = groupItems.every((item) => prev.has(item.asset.id));
        if (allSelected) {
          groupItems.forEach((item) => next.delete(item.asset.id));
        } else {
          groupItems.forEach((item) => next.add(item.asset.id));
        }
        return next;
      });
    },
    [allowDownload],
  );

  const selectedIds = Array.from(selectedAssets);
  const directSelectionUrl = allowDownload ? buildDirectDownloadUrl(realKey, selectedIds) : null;

  const downloadSelection = useCallback(async () => {
    if (!allowDownload || selectedAssets.size === 0) return;
    await triggerAssetIdsDownload(realKey, Array.from(selectedAssets));
  }, [allowDownload, realKey, selectedAssets]);

  return {
    selectedAssets,
    setSelectedAssets,
    onToggleAsset,
    getGroupSelectionStatus,
    onToggleGroup,
    directSelectionUrl,
    downloadSelection,
  };
}
