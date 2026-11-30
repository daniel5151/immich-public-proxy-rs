import { useState, useEffect, useRef, useCallback } from 'react';
import type { RefObject } from 'react';
import type { SafeAsset } from '../types/generated/SafeAsset';
import { HEADER_GAP } from '../lib/layout';
import { readSlideIdFromHash } from '../lib/format';

const DEFAULT_WINDOW = 40;

interface UseGalleryViewportArgs {
  assets: SafeAsset[];
  filteredAssets: SafeAsset[];
  headerHeight: number;
  isUploadingRef: RefObject<boolean>;
}

export interface GalleryViewport {
  displayCount: number;
  setDisplayCount: (updater: number | ((current: number) => number)) => void;
  resetWindow: () => void;
  galleryContainerRef: RefObject<HTMLDivElement | null>;
  observerRef: RefObject<HTMLDivElement | null>;
  pendingScrollRef: RefObject<(() => HTMLElement | null | undefined) | null>;
  didRestoreScrollRef: RefObject<boolean>;
  scrollElementUnderHeader: (el: HTMLElement, smooth?: boolean) => void;
  scrollToAssetId: (assetId: string) => void;
}

export function useGalleryViewport({
  assets,
  filteredAssets,
  headerHeight,
  isUploadingRef,
}: UseGalleryViewportArgs): GalleryViewport {
  const [displayCount, setDisplayCount] = useState<number>(() => {
    const defaultInitial = Math.min(DEFAULT_WINDOW, assets.length);
    let needed = defaultInitial;

    const slideId = readSlideIdFromHash();
    if (slideId) {
      const slideIndex = assets.findIndex((a) => a.id === slideId);
      if (slideIndex >= 0) {
        needed = Math.max(needed, Math.min(slideIndex + 1, assets.length));
      } else {
        window.location.hash = '';
      }
    }

    try {
      const atId = new URLSearchParams(window.location.search).get('at');
      if (atId) {
        const at = assets.findIndex((a) => a.id === atId);
        if (at > 0) {
          needed = Math.max(needed, Math.min(at + 12, assets.length));
        }
      }
    } catch {
      // Ignore parsing errors
    }

    return Math.min(needed, assets.length);
  });

  const galleryContainerRef = useRef<HTMLDivElement>(null);
  const observerRef = useRef<HTMLDivElement>(null);
  const pendingScrollRef = useRef<(() => HTMLElement | null | undefined) | null>(null);
  const didRestoreScrollRef = useRef(false);

  const resetWindow = useCallback(() => {
    setDisplayCount(Math.min(DEFAULT_WINDOW, filteredAssets.length));
  }, [filteredAssets.length]);

  const scrollElementUnderHeader = useCallback(
    (el: HTMLElement, smooth = false) => {
      const top = el.getBoundingClientRect().top + window.scrollY - (headerHeight + HEADER_GAP);
      window.scrollTo({ top, behavior: smooth ? 'smooth' : 'auto' });
    },
    [headerHeight],
  );

  const scrollToAssetId = useCallback(
    (assetId: string) => {
      const idx = filteredAssets.findIndex((a) => a.id === assetId);
      if (idx <= 0) return;
      const findEl = () =>
        galleryContainerRef.current?.querySelector<HTMLElement>(
          `.gallery-item[data-asset-id="${assetId}"]`,
        );
      const el = findEl();
      if (el) {
        scrollElementUnderHeader(el);
        return;
      }
      if (displayCount <= idx) {
        setDisplayCount(Math.min(idx + 12, filteredAssets.length));
      }
      pendingScrollRef.current = findEl;
    },
    [displayCount, filteredAssets, scrollElementUnderHeader],
  );

  useEffect(() => {
    const resolve = pendingScrollRef.current;
    if (!resolve) return;
    const el = resolve();
    if (el) {
      pendingScrollRef.current = null;
      scrollElementUnderHeader(el);
    }
  }, [displayCount, headerHeight, scrollElementUnderHeader]);

  // Restore scroll position once on mount from `?at=<assetId>`.
  useEffect(() => {
    if (didRestoreScrollRef.current) return;
    let targetId: string | null = null;
    try {
      targetId = new URLSearchParams(window.location.search).get('at');
    } catch {
      /* ignore */
    }
    if (!targetId) {
      didRestoreScrollRef.current = true;
      return;
    }
    const targetIdx = filteredAssets.findIndex((a) => a.id === targetId);
    if (targetIdx <= 0) {
      didRestoreScrollRef.current = true;
      return;
    }
    const el = galleryContainerRef.current?.querySelector<HTMLElement>(
      `.gallery-item[data-index="${targetIdx}"]`,
    );
    if (el) {
      didRestoreScrollRef.current = true;
      scrollElementUnderHeader(el);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [displayCount, filteredAssets.length, headerHeight, scrollElementUnderHeader]);

  // Lazy-load IntersectionObserver. Re-arms on displayCount changes so fast scrolls
  // keep chaining batches until the sentinel exits the rootMargin.
  useEffect(() => {
    const observerTarget = observerRef.current;
    if (!observerTarget) return;

    const observer = new IntersectionObserver(
      (entries) => {
        const entry = entries[0];
        if (entry.isIntersecting && !isUploadingRef.current) {
          setDisplayCount((current) => {
            if (current < filteredAssets.length) {
              return Math.min(current + 12, filteredAssets.length);
            }
            return current;
          });
        }
      },
      { rootMargin: '200px 0px 200px 0px' },
    );

    observer.observe(observerTarget);
    return () => observer.disconnect();
  }, [filteredAssets.length, displayCount, isUploadingRef]);

  return {
    displayCount,
    setDisplayCount,
    resetWindow,
    galleryContainerRef,
    observerRef,
    pendingScrollRef,
    didRestoreScrollRef,
    scrollElementUnderHeader,
    scrollToAssetId,
  };
}
