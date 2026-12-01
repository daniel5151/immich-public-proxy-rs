import { useState, useEffect, useRef, useMemo, useCallback } from 'react';
import type { ShareDetails } from '../types/generated/ShareDetails';
import type { SafeAsset } from '../types/generated/SafeAsset';
import { groupAssetsByDate } from '../lib/groupAssetsByDate';
import { readSlideIdFromHash } from '../lib/format';
import { getUploaderNameError } from '../lib/validation';
import {
  buildSafariEscapeUrl,
  detectInAppBrowser,
  isIOS,
  isIOSInAppBrowser,
  isMobileBrowser,
  supportsFileShare,
} from '../lib/platform';
import { DropOverlay } from '../components/DropOverlay';
import { UploadToast } from '../components/UploadToast';
import { NameModal } from '../components/NameModal';
import { SettingsModal } from '../components/SettingsModal';
import { SavePhotosModal } from '../components/SavePhotosModal';
import { OpenInBrowserModal } from '../components/OpenInBrowserModal';
import { GalleryGrid } from '../components/GalleryGrid';
import { GalleryLightbox } from '../components/GalleryLightbox';
import { useUploaderFilter } from '../hooks/useUploaderFilter';
import {
  useSelection,
  buildDirectDownloadUrl,
  triggerAssetIdsDownload,
} from '../hooks/useSelection';
import { useDateScrubber } from '../hooks/useDateScrubber';
import { useUpload } from '../hooks/useUpload';
import { useGalleryViewport } from '../hooks/useGalleryViewport';
import { useMobileSave, MOBILE_SHARE_MAX_ITEMS } from '../hooks/useMobileSave';

interface GalleryPageProps {
  details: ShareDetails;
}

type SortOrder = 'desc' | 'asc';

export function GalleryPage({ details }: GalleryPageProps) {
  const { link } = details;
  const realKey = link.key;
  const [assets, setAssets] = useState<SafeAsset[]>(() => link.assets);
  const allowDownload = link.allowDownload ?? false;
  const allowUpload = link.allowUpload ?? false;
  const showMetadata = link.showMetadata ?? true;

  const defaultSort: SortOrder = link.album?.order === 'asc' ? 'asc' : 'desc';
  const [sortOrder, setSortOrder] = useState<SortOrder>(defaultSort);

  const title =
    link.description ||
    link.album?.albumName ||
    (link.type === 'INDIVIDUAL' && assets.length === 1
      ? assets[0].originalFileName || 'Shared File'
      : 'Shared Files');
  const albumDescription = link.album?.description;

  const [showSettingsModal, setShowSettingsModal] = useState(false);

  // Sort assets when the viewer flips sort order (default order matches Immich's album config).
  const sortedAssets = useMemo(() => {
    if (sortOrder === defaultSort) return assets;
    return [...assets].reverse();
  }, [assets, sortOrder, defaultSort]);

  // Uploader + media-type filter.
  const {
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
  } = useUploaderFilter(sortedAssets);

  // Multi-select state + iOS-safe GET/ticket bulk download (only active when allowDownload).
  const {
    selectedAssets,
    setSelectedAssets,
    onToggleAsset,
    getGroupSelectionStatus,
    onToggleGroup,
    directSelectionUrl,
    downloadSelection,
  } = useSelection(filteredAssets, realKey, allowDownload);

  const [isDownloading, setIsDownloading] = useState(false);
  const [downloadHint, setDownloadHint] = useState<string | null>(null);
  const [showOpenInBrowserModal, setShowOpenInBrowserModal] = useState(false);
  const [inAppBannerDismissed, setInAppBannerDismissed] = useState(() => {
    try {
      return sessionStorage.getItem('ipp_inapp_banner_dismissed') === '1';
    } catch {
      return false;
    }
  });

  const iosDevice = useMemo(() => isIOS(), []);
  const inAppBrowserName = useMemo(() => detectInAppBrowser(), []);
  const inIOSInApp = useMemo(() => isIOSInAppBrowser(), []);
  const safariEscapeUrl = useMemo(() => buildSafariEscapeUrl(), []);
  const canUseMobileSave = useMemo(() => isMobileBrowser() && supportsFileShare(), []);

  const mobileSave = useMobileSave(realKey);

  useEffect(() => {
    if (!downloadHint) return;
    const id = setTimeout(() => setDownloadHint(null), 6500);
    return () => clearTimeout(id);
  }, [downloadHint]);

  // Lightbox state: tracks active slide by asset ID (immune to live SSE insertions).
  const [activeSlideId, setActiveSlideId] = useState<string | null>(() => {
    const initial = readSlideIdFromHash();
    return initial && link.assets.some((a) => a.id === initial) ? initial : null;
  });
  const lgOpenRef = useRef(activeSlideId !== null);
  const pushedLightboxHistoryRef = useRef(false);

  useEffect(() => {
    lgOpenRef.current = activeSlideId !== null;
  }, [activeSlideId]);

  const dateGroupRefs = useRef<Map<string, HTMLDivElement>>(new Map());
  const loadedAssetsRef = useRef<Set<string>>(new Set());
  const headerRef = useRef<HTMLDivElement | null>(null);
  const [headerHeight, setHeaderHeight] = useState(96);
  const isUploadingRef = useRef(false);

  const viewport = useGalleryViewport({
    assets,
    filteredAssets,
    headerHeight,
    isUploadingRef,
  });
  const { displayCount, galleryContainerRef, observerRef, resetWindow, scrollToAssetId } = viewport;

  const insertAndSortAsset = useCallback(
    (newAsset: SafeAsset) => {
      setAssets((prev) => {
        if (prev.some((a) => a.id === newAsset.id)) return prev;
        const next = [...prev, newAsset];
        const order = details.link.album?.order;
        if (order === 'asc') {
          next.sort((a, b) => {
            const ad = a.fileCreatedAt ? new Date(a.fileCreatedAt).getTime() : 0;
            const bd = b.fileCreatedAt ? new Date(b.fileCreatedAt).getTime() : 0;
            return ad - bd;
          });
        } else if (order === 'desc') {
          next.sort((a, b) => {
            const ad = a.fileCreatedAt ? new Date(a.fileCreatedAt).getTime() : 0;
            const bd = b.fileCreatedAt ? new Date(b.fileCreatedAt).getTime() : 0;
            return bd - ad;
          });
        }
        return next;
      });
      viewport.setDisplayCount((c) => c + 1);
    },
    [details.link.album?.order, viewport],
  );

  const {
    isUploading,
    uploadProgress,
    processingCount,
    uploadStatus,
    failedCount,
    isDragOver,
    showNameModal,
    uploaderName,
    setUploaderName,
    fileInputRef,
    triggerFileInput,
    handleCancelNameModal,
    onConfirmName,
    onFileChange,
    onDragEnter,
    onDragLeave,
    onDragOver,
    onDrop,
    cancelUpload,
    retryFailed,
    dismissUploadStatus,
  } = useUpload({ realKey, allowUpload, onAssetReady: insertAndSortAsset });

  useEffect(() => {
    isUploadingRef.current = isUploading;
  }, [isUploading]);

  // Lightbox open / slide-change / close + Android hardware/gesture Back button sync.
  const openLightbox = useCallback((assetId: string) => {
    setActiveSlideId(assetId);
    try {
      const url = new URL(window.location.href);
      url.searchParams.delete('at');
      url.hash = `slide=${encodeURIComponent(assetId)}`;
      history.pushState({ ippLightbox: true }, '', url.pathname + url.search + url.hash);
      pushedLightboxHistoryRef.current = true;
    } catch {
      /* ignore */
    }
  }, []);

  const handleActiveAssetChange = useCallback((assetId: string | null) => {
    setActiveSlideId(assetId);
    if (!assetId) return;
    try {
      const url = new URL(window.location.href);
      url.searchParams.delete('at');
      url.hash = `slide=${encodeURIComponent(assetId)}`;
      history.replaceState(history.state, '', url.pathname + url.search + url.hash);
    } catch {
      /* ignore */
    }
  }, []);

  const finishLightboxClose = useCallback(
    (lastAssetId: string | null) => {
      setActiveSlideId(null);
      if (!lastAssetId) return;
      try {
        const url = new URL(window.location.href);
        url.hash = '';
        const idx = filteredAssets.findIndex((a) => a.id === lastAssetId);
        if (idx > 0) {
          url.searchParams.set('at', lastAssetId);
        } else {
          url.searchParams.delete('at');
        }
        history.replaceState(history.state, '', url.pathname + url.search);
      } catch {
        /* ignore */
      }
      scrollToAssetId(lastAssetId);
    },
    [filteredAssets, scrollToAssetId],
  );

  const handleLightboxClose = useCallback(
    (lastAssetId: string | null) => {
      if (pushedLightboxHistoryRef.current) {
        pushedLightboxHistoryRef.current = false;
        // Pop the entry pushed by openLightbox, then sync `?at=` and scroll.
        history.back();
        setTimeout(() => finishLightboxClose(lastAssetId), 0);
      } else {
        finishLightboxClose(lastAssetId);
      }
    },
    [finishLightboxClose],
  );

  useEffect(() => {
    const onPopState = () => {
      const hashId = readSlideIdFromHash();
      if (!hashId && lgOpenRef.current) {
        const last = activeSlideId;
        pushedLightboxHistoryRef.current = false;
        finishLightboxClose(last);
      } else if (hashId && filteredAssets.some((a) => a.id === hashId)) {
        setActiveSlideId(hashId);
      }
    };
    window.addEventListener('popstate', onPopState);
    return () => window.removeEventListener('popstate', onPopState);
  }, [activeSlideId, filteredAssets, finishLightboxClose]);

  // CSP compliance: error boundary for missing thumbnails.
  useEffect(() => {
    const handleError = (e: ErrorEvent) => {
      const target = e.target as HTMLElement;
      if (target.tagName === 'IMG') {
        const item = target.closest('.tile-wrapper');
        if (item) item.classList.add('thumb-error');
      }
    };
    window.addEventListener('error', handleError, true);
    return () => window.removeEventListener('error', handleError, true);
  }, []);

  // Keyboard shortcuts (Escape clears selection, Ctrl/Cmd+A selects all filtered when downloads allowed).
  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (
        lgOpenRef.current ||
        showSettingsModal ||
        showNameModal ||
        showOpenInBrowserModal ||
        mobileSave.state.phase !== 'idle'
      ) {
        return;
      }
      const tag = (e.target as HTMLElement).tagName;
      if (tag === 'INPUT' || tag === 'TEXTAREA') return;

      if (e.key === 'Escape' && selectedAssets.size > 0) {
        e.preventDefault();
        setSelectedAssets(new Set());
      }

      if (allowDownload && (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'a') {
        e.preventDefault();
        setSelectedAssets(new Set(filteredAssets.map((a) => a.id)));
      }
    };

    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [
    allowDownload,
    filteredAssets,
    selectedAssets.size,
    setSelectedAssets,
    showNameModal,
    showOpenInBrowserModal,
    showSettingsModal,
    mobileSave.state.phase,
  ]);

  const groups = useMemo(() => groupAssetsByDate(filteredAssets), [filteredAssets]);

  const albumStats = useMemo(() => {
    let photos = 0;
    let videos = 0;
    for (const a of filteredAssets) {
      if (a.type === 'VIDEO') videos++;
      else photos++;
    }
    const parts: string[] = [];
    if (photos > 0) parts.push(`${photos} photo${photos !== 1 ? 's' : ''}`);
    if (videos > 0) parts.push(`${videos} video${videos !== 1 ? 's' : ''}`);
    return parts.join(' · ');
  }, [filteredAssets]);

  useEffect(() => {
    const measure = () => {
      const h = headerRef.current?.offsetHeight ?? 96;
      setHeaderHeight(h);
      document.documentElement.style.setProperty('--header-h', `${h}px`);
    };
    measure();
    window.addEventListener('resize', measure);
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(measure) : null;
    if (ro && headerRef.current) ro.observe(headerRef.current);
    return () => {
      window.removeEventListener('resize', measure);
      ro?.disconnect();
    };
  }, []);

  const {
    scrubberRef,
    scrubberTop,
    scrubberHeight,
    isScrubbing,
    setIsScrubbing,
    scrubLabel,
    scrubY,
    activeDateLabel,
    activeIndicatorY,
    scrubberSegments,
    scrubToClientY,
    resetTailAnchor,
    SCRUBBER_PAD,
  } = useDateScrubber({
    filteredAssets,
    groups,
    headerHeight,
    viewport,
    dateGroupRefs,
    lgOpenRef,
  });

  // Reset display window when filters or sort order change (skip initial mount).
  const didMountFilterResetRef = useRef(false);
  useEffect(() => {
    if (!didMountFilterResetRef.current) {
      didMountFilterResetRef.current = true;
      return;
    }
    resetWindow();
    resetTailAnchor();
  }, [enabledUploaders, mediaTypeFilter, sortOrder]); // eslint-disable-line react-hooks/exhaustive-deps

  const filteredDirectDownloadUrl = useMemo(() => {
    if (!isFilterActive) return `/share/${encodeURIComponent(realKey)}/download`;
    return buildDirectDownloadUrl(
      realKey,
      filteredAssets.map((a) => a.id),
    );
  }, [isFilterActive, realKey, filteredAssets]);

  const showIosZipHint = useCallback(() => {
    if (iosDevice && !inIOSInApp) {
      setDownloadHint('Saving ZIP to your Files app → Downloads');
    }
  }, [iosDevice, inIOSInApp]);

  const startDownloadSpinner = useCallback(() => {
    setIsDownloading(true);
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      window.removeEventListener('focus', finish);
      clearTimeout(fallback);
      setIsDownloading(false);
    };
    const fallback = setTimeout(finish, 2000);
    window.addEventListener('focus', finish);
  }, []);

  const triggerZipOrFileDownload = useCallback(
    (targetAssets: SafeAsset[]) => {
      if (targetAssets.length === 0) return;
      if (inIOSInApp) {
        setShowOpenInBrowserModal(true);
        return;
      }
      startDownloadSpinner();
      if (targetAssets.length === 1 && targetAssets[0].downloadUrl) {
        if (iosDevice) {
          setDownloadHint('Saving file to your Files app → Downloads');
        }
        window.location.assign(targetAssets[0].downloadUrl);
        return;
      }
      showIosZipHint();
      void triggerAssetIdsDownload(
        realKey,
        targetAssets.map((a) => a.id),
      ).catch((err) => {
        console.error('Download failed:', err);
        setIsDownloading(false);
      });
    },
    [inIOSInApp, iosDevice, realKey, showIosZipHint, startDownloadSpinner],
  );

  const handleDownloadAll = (e: React.MouseEvent<HTMLAnchorElement>) => {
    // Filtered small set on mobile: offer direct Save to Photos via Web Share.
    if (
      isFilterActive &&
      canUseMobileSave &&
      filteredAssets.length > 0 &&
      filteredAssets.length <= MOBILE_SHARE_MAX_ITEMS
    ) {
      e.preventDefault();
      void mobileSave.startSave(filteredAssets);
      return;
    }

    // Full album or large ZIP inside Messenger/FB/IG iOS WebView: prompt to open Safari.
    if (inIOSInApp) {
      e.preventDefault();
      setShowOpenInBrowserModal(true);
      return;
    }

    startDownloadSpinner();
    showIosZipHint();
    if (isFilterActive && !filteredDirectDownloadUrl && filteredAssets.length > 0) {
      e.preventDefault();
      void triggerAssetIdsDownload(
        realKey,
        filteredAssets.map((a) => a.id),
      ).catch((err) => {
        console.error('Filtered download failed:', err);
        setIsDownloading(false);
      });
    }
  };

  const handleDownloadSelection = (e: React.MouseEvent<HTMLAnchorElement>) => {
    const selectedList = assets.filter((a) => selectedAssets.has(a.id));
    if (selectedList.length === 0) {
      e.preventDefault();
      return;
    }

    // Mobile browser with Web Share file support (including iOS Safari & iOS Messenger WKWebView):
    // save up to 20 selected items straight to Photos via the native share sheet!
    if (canUseMobileSave && selectedList.length <= MOBILE_SHARE_MAX_ITEMS) {
      e.preventDefault();
      void mobileSave.startSave(selectedList);
      return;
    }

    // >20 selected items inside iOS in-app browser: ZIP downloads are blocked by WKWebView.
    if (inIOSInApp) {
      e.preventDefault();
      setShowOpenInBrowserModal(true);
      return;
    }

    startDownloadSpinner();
    showIosZipHint();
    if (!directSelectionUrl) {
      e.preventDefault();
      void downloadSelection().catch((err) => {
        console.error('Selection download failed:', err);
        setIsDownloading(false);
      });
    }
  };

  const handleLightboxMobileDownload = useCallback(
    (asset: SafeAsset) => {
      if (canUseMobileSave) {
        void mobileSave.startSave([asset]);
      } else if (inIOSInApp) {
        setShowOpenInBrowserModal(true);
      }
    },
    [canUseMobileSave, inIOSInApp, mobileSave],
  );

  const dismissInAppBanner = () => {
    setInAppBannerDismissed(true);
    try {
      sessionStorage.setItem('ipp_inapp_banner_dismissed', '1');
    } catch {
      /* ignore */
    }
  };

  const openSettings = () => {
    if (enabledUploaders === null && hasMultipleUploaders) {
      setEnabledUploaders(new Set(distinctUploaders));
    }
    setUploaderName(localStorage.getItem('uploader_name') || '');
    setShowSettingsModal(true);
  };

  const closeSettings = () => {
    const name = uploaderName.trim();
    if (name && !getUploaderNameError(name)) {
      localStorage.setItem('uploader_name', name);
    }
    setShowSettingsModal(false);
  };

  const handleSettingsNameBlur = () => {
    const name = uploaderName.trim();
    if (name && !getUploaderNameError(name)) {
      localStorage.setItem('uploader_name', name);
    }
  };

  const showControlsBar =
    assets.length > 0 && ((hasPhotos && hasVideos) || assets.length > 1 || isUploaderFilterActive);

  return (
    <div
      id="gallery-root"
      onDragEnter={onDragEnter}
      onDragLeave={onDragLeave}
      onDragOver={onDragOver}
      onDrop={onDrop}
    >
      <title>{title}</title>

      <DropOverlay visible={isDragOver} />

      {/* Selection floating bar (only when downloads are allowed) */}
      {allowDownload && (
        <div id="selection-bar" className={selectedAssets.size > 0 ? 'active' : ''}>
          <button
            type="button"
            className="icon-btn"
            aria-label="Clear selection"
            onClick={() => setSelectedAssets(new Set())}
          >
            ✕
          </button>
          <div className="selection-count">{selectedAssets.size} selected</div>
          <div className="selection-actions">
            {selectedAssets.size < filteredAssets.length && (
              <button
                type="button"
                className="selection-text-btn"
                onClick={() => setSelectedAssets(new Set(filteredAssets.map((a) => a.id)))}
              >
                Select all ({filteredAssets.length})
              </button>
            )}
            <a
              className={`icon-btn ${isDownloading ? 'disabled' : ''}`}
              href={directSelectionUrl ?? `#download-selection`}
              title="Download selection"
              aria-label="Download selection"
              onClick={handleDownloadSelection}
            >
              {isDownloading ? (
                <span className="loader-small" />
              ) : (
                <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
                  <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" />
                  <polyline points="7 10 12 15 17 10" />
                  <line x1="12" y1="15" x2="12" y2="3" />
                </svg>
              )}
            </a>
          </div>
        </div>
      )}

      {/* Main Header */}
      <div id="header" ref={headerRef}>
        <h1>{title}</h1>
        <div className="header-actions">
          {allowUpload && (
            <div id="upload-action">
              <button
                type="button"
                className={isUploading ? 'header-btn disabled' : 'header-btn'}
                disabled={isUploading}
                onClick={triggerFileInput}
              >
                <img src="/images/align-top-svgrepo-com.svg" alt="" className="header-icon" />
                <span>Upload</span>
              </button>
              <input
                type="file"
                multiple
                accept="image/*,video/*"
                className="hidden-file-input"
                ref={fileInputRef}
                onChange={onFileChange}
              />
            </div>
          )}
          {allowDownload && filteredAssets.length > 0 && (
            <div id="download-all">
              <a
                href={filteredDirectDownloadUrl ?? `#download-filtered`}
                title={isFilterActive ? `Download ${filteredAssets.length} filtered` : 'Download all'}
                className={`header-btn ${isDownloading ? 'disabled' : ''}`}
                onClick={handleDownloadAll}
              >
                {isDownloading ? (
                  <span className="loader-small" />
                ) : (
                  <img src="/images/align-bottom-svgrepo-com.svg" alt="" className="header-icon" />
                )}
                <span>
                  {isDownloading
                    ? 'Preparing…'
                    : isFilterActive
                      ? `Download (${filteredAssets.length})`
                      : 'Download all'}
                </span>
              </a>
            </div>
          )}
          {(allowUpload || hasMultipleUploaders) && (
            <button
              type="button"
              onClick={openSettings}
              title="Settings"
              aria-label="Settings"
              className="header-btn-circle"
              style={{ position: 'relative' }}
            >
              <svg
                xmlns="http://www.w3.org/2000/svg"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
                strokeLinejoin="round"
                className="header-icon"
              >
                <circle cx="12" cy="12" r="3" />
                <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
              </svg>
              {isUploaderFilterActive && <span className="filter-dot" />}
            </button>
          )}
        </div>
      </div>

      {inIOSInApp && allowDownload && !inAppBannerDismissed && (
        <div className="inapp-banner" role="region" aria-label="Browser notice">
          <span className="inapp-banner-text">
            Viewing in {inAppBrowserName}.{' '}
            {safariEscapeUrl ? (
              <a href={safariEscapeUrl} className="inapp-banner-link">
                Open in Safari
              </a>
            ) : (
              <button
                type="button"
                className="inapp-banner-link"
                onClick={() => setShowOpenInBrowserModal(true)}
              >
                Open in Safari
              </button>
            )}{' '}
            for Download All.
          </span>
          <button
            type="button"
            className="inapp-banner-close"
            aria-label="Dismiss notice"
            onClick={dismissInAppBanner}
          >
            ✕
          </button>
        </div>
      )}

      {albumDescription && (
        <div id="album-description">
          <h2>{albumDescription}</h2>
        </div>
      )}

      {/* Stats + compact filter/sort toolbar */}
      {(albumStats || showControlsBar) && (
        <div className="gallery-toolbar">
          {albumStats && <div className="album-stats">{albumStats}</div>}
          {showControlsBar && (
            <div className="gallery-controls">
              {hasPhotos && hasVideos && (
                <div className="segmented-control" role="group" aria-label="Filter by media type">
                  {(['all', 'IMAGE', 'VIDEO'] as const).map((kind) => (
                    <button
                      key={kind}
                      type="button"
                      className={`seg-btn ${mediaTypeFilter === kind ? 'active' : ''}`}
                      onClick={() => setMediaTypeFilter(kind)}
                    >
                      {kind === 'all' ? 'All' : kind === 'IMAGE' ? 'Photos' : 'Videos'}
                    </button>
                  ))}
                </div>
              )}

              {assets.length > 1 && (
                <button
                  type="button"
                  className="chip-btn"
                  title="Toggle sort order"
                  onClick={() => setSortOrder((o) => (o === 'desc' ? 'asc' : 'desc'))}
                >
                  {sortOrder === 'desc' ? '↓ Newest' : '↑ Oldest'}
                </button>
              )}

              {isUploaderFilterActive && enabledUploaders && (
                <button
                  type="button"
                  className="chip-btn chip-active"
                  onClick={openSettings}
                  title="Edit uploader filter"
                >
                  <span>
                    Uploaders: {enabledUploaders.size}/{distinctUploaders.length}
                  </span>
                  <span
                    className="chip-clear"
                    role="button"
                    tabIndex={0}
                    aria-label="Clear uploader filter"
                    onClick={(e) => {
                      e.stopPropagation();
                      setEnabledUploaders(null);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' || e.key === ' ') {
                        e.stopPropagation();
                        setEnabledUploaders(null);
                      }
                    }}
                  >
                    ✕
                  </span>
                </button>
              )}
            </div>
          )}
        </div>
      )}

      {/* Empty states */}
      {filteredAssets.length === 0 ? (
        <div className="empty-state">
          {assets.length === 0 ? (
            <>
              <p className="empty-state-title">This album is empty</p>
              {allowUpload && (
                <button type="button" className="modal-btn-confirm" onClick={triggerFileInput}>
                  Upload photos or videos
                </button>
              )}
            </>
          ) : (
            <>
              <p className="empty-state-title">No items match the current filter</p>
              <button type="button" className="header-btn" onClick={resetFilters}>
                Reset filters
              </button>
            </>
          )}
        </div>
      ) : (
        <GalleryGrid
          containerRef={galleryContainerRef}
          groups={groups}
          displayCount={displayCount}
          realKey={realKey}
          allowDownload={allowDownload}
          showUploaderBadges={hasMultipleUploaders}
          selectedAssets={selectedAssets}
          loadedAssetsRef={loadedAssetsRef}
          dateGroupRefs={dateGroupRefs}
          getGroupSelectionStatus={getGroupSelectionStatus}
          onToggleGroup={onToggleGroup}
          onToggleAsset={onToggleAsset}
          onOpenAsset={openLightbox}
        />
      )}

      {/* React-native Lightbox */}
      <GalleryLightbox
        assets={filteredAssets}
        realKey={realKey}
        allowDownload={allowDownload}
        showMetadata={showMetadata}
        showUploaderBadges={hasMultipleUploaders}
        activeAssetId={activeSlideId}
        onActiveAssetChange={handleActiveAssetChange}
        onClose={handleLightboxClose}
        onMobileDownload={
          canUseMobileSave || inIOSInApp ? handleLightboxMobileDownload : undefined
        }
      />

      {/* Proportional Date Scrubber */}
      {groups.length > 1 && scrubberHeight > 0 && (
        <div
          ref={scrubberRef}
          className={`date-scrubber ${isScrubbing ? 'scrubbing' : ''}`}
          style={{
            top: `${scrubberTop}px`,
            height: `${scrubberHeight}px`,
            paddingTop: SCRUBBER_PAD,
            paddingBottom: SCRUBBER_PAD,
          }}
          onMouseDown={(e) => {
            e.preventDefault();
            setIsScrubbing(true);
            scrubToClientY(e.clientY);
          }}
          onTouchStart={(e) => {
            if (e.touches.length > 0) {
              setIsScrubbing(true);
              scrubToClientY(e.touches[0].clientY);
            }
          }}
        >
          {isScrubbing && scrubLabel && (
            <div className="scrubber-bubble" style={{ top: `${scrubY}px` }}>
              {scrubLabel}
            </div>
          )}

          {!isScrubbing && activeDateLabel && (
            <div className="scrubber-indicator" style={{ top: `${activeIndicatorY}px` }} />
          )}

          {scrubberSegments.map((seg) => (
            <div
              key={seg.label}
              className="scrubber-segment"
              style={{ height: `${seg.height}px` }}
            >
              {seg.hasLabel && <span className="scrubber-year">{seg.year}</span>}
              {seg.hasDot && <span className="scrubber-dot" />}
            </div>
          ))}
        </div>
      )}

      <div id="loading-observer" ref={observerRef} style={{ height: '1px', width: '100%' }} />

      {(displayCount < filteredAssets.length || isUploading) && (
        <div id="loading-spinner">
          <span className="loader" />
        </div>
      )}

      <UploadToast
        isUploading={isUploading}
        uploadProgress={uploadProgress}
        processingCount={processingCount}
        uploadStatus={uploadStatus}
        failedCount={failedCount}
        onCancel={cancelUpload}
        onRetryFailed={retryFailed}
        onDismiss={dismissUploadStatus}
      />

      {downloadHint && (
        <div className="download-hint-toast" role="status" aria-live="polite">
          <span>📦 {downloadHint}</span>
          <button
            type="button"
            className="toast-close-btn"
            aria-label="Dismiss notice"
            onClick={() => setDownloadHint(null)}
          >
            ✕
          </button>
        </div>
      )}

      <SavePhotosModal
        state={mobileSave.state}
        onTriggerShare={() => {
          void mobileSave.triggerNativeShare().then((saved) => {
            if (saved) setSelectedAssets(new Set());
          });
        }}
        onFallbackDownload={triggerZipOrFileDownload}
        onOpenInBrowserFallback={() => setShowOpenInBrowserModal(true)}
        onClose={mobileSave.close}
      />

      {showOpenInBrowserModal && (
        <OpenInBrowserModal
          appName={inAppBrowserName || 'This app'}
          onClose={() => setShowOpenInBrowserModal(false)}
        />
      )}

      {showNameModal && (
        <NameModal
          uploaderName={uploaderName}
          onNameChange={setUploaderName}
          onConfirm={onConfirmName}
          onCancel={handleCancelNameModal}
        />
      )}

      {showSettingsModal && (
        <SettingsModal
          hasMultipleUploaders={hasMultipleUploaders}
          allowUpload={allowUpload}
          distinctUploaders={distinctUploaders}
          enabledUploaders={enabledUploaders}
          uploaderCounts={uploaderCounts}
          filteredCount={filteredAssets.length}
          totalCount={assets.length}
          uploaderName={uploaderName}
          onToggleUploader={toggleUploader}
          onSelectAllUploaders={() => setEnabledUploaders(new Set(distinctUploaders))}
          onClearAllUploaders={() => setEnabledUploaders(new Set())}
          onNameChange={setUploaderName}
          onNameBlur={handleSettingsNameBlur}
          onClose={closeSettings}
        />
      )}
    </div>
  );
}
