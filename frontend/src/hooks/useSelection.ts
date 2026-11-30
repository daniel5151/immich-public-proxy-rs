import { useState, useRef, useEffect, useCallback } from 'react';
import type { SafeAsset } from '../types/generated/SafeAsset';

/**
 * Triggers a native browser ZIP download for an arbitrary number of asset IDs
 * using a hidden same-origin POST form, avoiding GET URL-length (`414`) limits
 * while preserving browser-native streaming downloads.
 */
export function submitAssetIdsDownload(realKey: string, ids: Iterable<string>) {
  const idList = Array.from(ids);
  if (idList.length === 0) return;

  const form = document.createElement('form');
  form.method = 'POST';
  form.action = `/share/${encodeURIComponent(realKey)}/download`;
  form.style.display = 'none';

  const input = document.createElement('input');
  input.type = 'hidden';
  input.name = 'asset_ids';
  input.value = idList.join(',');
  form.appendChild(input);

  document.body.appendChild(form);
  form.submit();
  form.remove();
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

  const downloadSelection = useCallback(() => {
    if (!allowDownload || selectedAssets.size === 0) return;
    submitAssetIdsDownload(realKey, selectedAssets);
  }, [allowDownload, realKey, selectedAssets]);

  return {
    selectedAssets,
    setSelectedAssets,
    onToggleAsset,
    getGroupSelectionStatus,
    onToggleGroup,
    downloadSelection,
  };
}
