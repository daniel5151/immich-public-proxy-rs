import { useState, useMemo } from 'react';
import type { SafeAsset } from '../types/generated/SafeAsset';

export type MediaTypeFilter = 'all' | 'IMAGE' | 'VIDEO';

/**
 * Uploader + media-type filter state derived from the full asset list.
 * `enabledUploaders` is `null` until narrowed (`null` = show all uploaders).
 */
export function useUploaderFilter(assets: SafeAsset[]) {
  const [enabledUploaders, setEnabledUploaders] = useState<Set<string> | null>(null);
  const [mediaTypeFilter, setMediaTypeFilter] = useState<MediaTypeFilter>('all');

  const uploaderCounts = useMemo(() => {
    const counts = new Map<string, number>();
    for (const asset of assets) {
      const name = asset.uploaderName ?? 'Unknown';
      counts.set(name, (counts.get(name) ?? 0) + 1);
    }
    return counts;
  }, [assets]);

  const distinctUploaders = useMemo(() => {
    return Array.from(uploaderCounts.keys()).sort((a, b) => a.localeCompare(b));
  }, [uploaderCounts]);

  const hasMultipleUploaders = distinctUploaders.length >= 2;

  const { hasPhotos, hasVideos } = useMemo(() => {
    let photos = false;
    let videos = false;
    for (const a of assets) {
      if (a.type === 'VIDEO') videos = true;
      else photos = true;
      if (photos && videos) break;
    }
    return { hasPhotos: photos, hasVideos: videos };
  }, [assets]);

  const isUploaderFilterActive =
    enabledUploaders !== null && enabledUploaders.size < distinctUploaders.length;
  const isFilterActive = isUploaderFilterActive || mediaTypeFilter !== 'all';

  const filteredAssets = useMemo(() => {
    if (!enabledUploaders && mediaTypeFilter === 'all') return assets;
    return assets.filter((a) => {
      if (mediaTypeFilter !== 'all' && a.type !== mediaTypeFilter) {
        return false;
      }
      if (enabledUploaders) {
        const name = a.uploaderName ?? 'Unknown';
        if (!enabledUploaders.has(name)) return false;
      }
      return true;
    });
  }, [assets, enabledUploaders, mediaTypeFilter]);

  const toggleUploader = (name: string) => {
    setEnabledUploaders((prev) => {
      const next = new Set(prev ?? distinctUploaders);
      if (next.has(name)) {
        next.delete(name);
      } else {
        next.add(name);
      }
      return next;
    });
  };

  const resetFilters = () => {
    setEnabledUploaders(null);
    setMediaTypeFilter('all');
  };

  return {
    enabledUploaders,
    setEnabledUploaders,
    mediaTypeFilter,
    setMediaTypeFilter,
    uploaderCounts,
    distinctUploaders,
    hasMultipleUploaders,
    hasPhotos,
    hasVideos,
    isUploaderFilterActive,
    isFilterActive,
    filteredAssets,
    toggleUploader,
    resetFilters,
  };
}
