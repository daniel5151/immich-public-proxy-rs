import { useState, useEffect, useMemo, useRef, useCallback } from 'react';
import Lightbox from 'yet-another-react-lightbox';
import type { Slide, SlideImage, SlideVideo } from 'yet-another-react-lightbox';
import Zoom from 'yet-another-react-lightbox/plugins/zoom';
import Video from 'yet-another-react-lightbox/plugins/video';
import Fullscreen from 'yet-another-react-lightbox/plugins/fullscreen';
import Thumbnails from 'yet-another-react-lightbox/plugins/thumbnails';
import 'yet-another-react-lightbox/styles.css';
import 'yet-another-react-lightbox/plugins/thumbnails.css';
import type { SafeAsset } from '../types/generated/SafeAsset';
import { formatCaptureDateTime, formatDurationMs } from '../lib/format';

type GallerySlide = (SlideImage | SlideVideo) & {
  assetId: string;
  thumbSrc: string;
};

interface GalleryLightboxProps {
  assets: SafeAsset[];
  realKey: string;
  allowDownload: boolean;
  showMetadata: boolean;
  showUploaderBadges: boolean;
  activeAssetId: string | null;
  onActiveAssetChange: (assetId: string | null) => void;
  onClose: (lastAssetId: string | null) => void;
  /** Optional mobile Web Share handler so single-item saves land straight in Photos. */
  onMobileDownload?: (asset: SafeAsset) => void;
}

/**
 * React-native lightbox powered by yet-another-react-lightbox:
 * - Touch swipe, pinch-to-zoom, double-tap zoom, and pull-down-to-close on mobile/Android
 * - Native HTML5 video playback with poster and vertical containment
 * - Lazy-loaded desktop thumbnail filmstrip (zero eager full-album thumbnail bursts)
 * - Copy direct photo link (#slide=<id>), metadata info toggle, and iOS-safe downloads
 * - Tracks slides by asset ID so live SSE uploads never tear down or shift the open view
 */
export function GalleryLightbox({
  assets,
  realKey,
  allowDownload,
  showMetadata,
  showUploaderBadges,
  activeAssetId,
  onActiveAssetChange,
  onClose,
  onMobileDownload,
}: GalleryLightboxProps) {
  const [isMobile, setIsMobile] = useState(() =>
    typeof window !== 'undefined' ? window.matchMedia('(max-width: 640px)').matches : false,
  );
  const [copiedAssetId, setCopiedAssetId] = useState<string | null>(null);
  const [showInfo, setShowInfo] = useState(false);
  const lastViewedIdRef = useRef<string | null>(activeAssetId);

  useEffect(() => {
    const mq = window.matchMedia('(max-width: 640px)');
    const onChange = (e: MediaQueryListEvent) => setIsMobile(e.matches);
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, []);

  const slides: GallerySlide[] = useMemo(() => {
    return assets.map((asset) => {
      const previewUrl = `/share/photo/${realKey}/${asset.id}/preview`;
      const thumbSrc = `/share/photo/${realKey}/${asset.id}/thumbnail`;

      if (asset.type === 'VIDEO') {
        return {
          type: 'video',
          assetId: asset.id,
          thumbSrc,
          poster: previewUrl,
          controls: true,
          playsInline: true,
          sources: [
            {
              // Immich /video/playback transcodes to H.264/AAC MP4 regardless of source container.
              src: `/share/video/${realKey}/${asset.id}`,
              type: 'video/mp4',
            },
          ],
        };
      }

      return {
        type: 'image',
        assetId: asset.id,
        thumbSrc,
        src: previewUrl,
        alt: asset.originalFileName || '',
      };
    });
  }, [assets, realKey]);

  const currentIndex = useMemo(() => {
    if (!activeAssetId) return -1;
    return assets.findIndex((a) => a.id === activeAssetId);
  }, [assets, activeAssetId]);

  const isOpen = currentIndex >= 0;
  const currentAsset = isOpen ? assets[currentIndex] : null;

  useEffect(() => {
    if (currentAsset) {
      lastViewedIdRef.current = currentAsset.id;
    }
  }, [currentAsset]);

  const copied = copiedAssetId !== null && copiedAssetId === currentAsset?.id;

  const handleCopyLink = useCallback(async () => {
    if (!currentAsset) return;
    const assetId = currentAsset.id;
    const url = new URL(window.location.href);
    url.searchParams.delete('at');
    url.hash = `slide=${encodeURIComponent(assetId)}`;
    try {
      await navigator.clipboard.writeText(url.toString());
      setCopiedAssetId(assetId);
      setTimeout(() => {
        setCopiedAssetId((prev) => (prev === assetId ? null : prev));
      }, 1800);
    } catch {
      // Fallback: ignore on non-HTTPS contexts without clipboard API
    }
  }, [currentAsset]);

  const plugins = useMemo(
    () => (isMobile ? [Zoom, Video] : [Zoom, Video, Fullscreen, Thumbnails]),
    [isMobile],
  );

  const captureDate = currentAsset ? formatCaptureDateTime(currentAsset.fileCreatedAt) : null;
  const durationLabel =
    currentAsset?.type === 'VIDEO' ? formatDurationMs(currentAsset.durationMs) : null;
  const hasInfo =
    showMetadata &&
    Boolean(
      captureDate ||
        currentAsset?.originalFileName ||
        (showUploaderBadges && currentAsset?.uploaderName) ||
        durationLabel,
    );

  const toolbarButtons = useMemo(() => {
    const btns: React.ReactNode[] = [];

    if (currentAsset) {
      btns.push(
        <button
          key="copy-link"
          type="button"
          className="yarl__button ipp-lb-btn"
          title={copied ? 'Link copied!' : 'Copy link to photo'}
          aria-label="Copy link to photo"
          onClick={() => void handleCopyLink()}
        >
          {copied ? (
            <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="#4ade80" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
              <polyline points="20 6 9 17 4 12" />
            </svg>
          ) : (
            <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
              <path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71" />
              <path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71" />
            </svg>
          )}
        </button>,
      );
    }

    if (hasInfo) {
      btns.push(
        <button
          key="info"
          type="button"
          className={`yarl__button ipp-lb-btn ${showInfo ? 'active' : ''}`}
          title="Photo info"
          aria-label="Toggle photo info"
          aria-pressed={showInfo}
          onClick={() => setShowInfo((v) => !v)}
        >
          <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
            <circle cx="12" cy="12" r="10" />
            <line x1="12" y1="16" x2="12" y2="12" />
            <line x1="12" y1="8" x2="12.01" y2="8" />
          </svg>
        </button>,
      );
    }

    if (allowDownload && currentAsset?.downloadUrl) {
      if (onMobileDownload) {
        btns.push(
          <button
            key="download"
            type="button"
            className="yarl__button ipp-lb-btn"
            title="Save to Photos"
            aria-label="Save to Photos"
            onClick={() => onMobileDownload(currentAsset)}
          >
            <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
              <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" />
              <polyline points="7 10 12 15 17 10" />
              <line x1="12" y1="15" x2="12" y2="3" />
            </svg>
          </button>,
        );
      } else {
        // No target="_blank": backend sends Content-Disposition: attachment so
        // desktop & mobile browsers download cleanly in-place.
        btns.push(
          <a
            key="download"
            href={currentAsset.downloadUrl}
            className="yarl__button ipp-lb-btn"
            title="Download original"
            aria-label="Download original"
          >
            <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
              <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" />
              <polyline points="7 10 12 15 17 10" />
              <line x1="12" y1="15" x2="12" y2="3" />
            </svg>
          </a>,
        );
      }
    }

    btns.push('close');
    return btns;
  }, [allowDownload, copied, currentAsset, handleCopyLink, hasInfo, onMobileDownload, showInfo]);

  return (
    <Lightbox
      open={isOpen}
      close={() => onClose(lastViewedIdRef.current)}
      index={Math.max(0, currentIndex)}
      slides={slides}
      plugins={plugins}
      carousel={{
        preload: 2,
        finite: false,
      }}
      animation={{
        fade: 200,
        swipe: 280,
      }}
      controller={{
        closeOnPullDown: true,
        closeOnBackdropClick: true,
      }}
      zoom={{
        maxZoomPixelRatio: 4,
        doubleTapDelay: 250,
        doubleClickDelay: 300,
        scrollToZoom: true,
      }}
      thumbnails={{
        position: 'bottom',
        width: 84,
        height: 60,
        border: 0,
        borderRadius: 4,
        padding: 0,
        gap: 8,
        showToggle: true,
      }}
      toolbar={{ buttons: toolbarButtons }}
      on={{
        view: ({ index }) => {
          const asset = assets[index];
          if (asset && asset.id !== activeAssetId) {
            lastViewedIdRef.current = asset.id;
            onActiveAssetChange(asset.id);
          }
        },
      }}
      render={{
        // On mobile, hide side arrows so photos get edge-to-edge space; swipe navigates.
        buttonPrev: isMobile ? () => null : undefined,
        buttonNext: isMobile ? () => null : undefined,
        // Native lazy-loaded filmstrip thumbnails: avoids eager-fetching hundreds of tiles.
        thumbnail: ({ slide }: { slide: Slide }) => {
          const s = slide as GallerySlide;
          return (
            <img
              src={s.thumbSrc}
              alt=""
              loading="lazy"
              decoding="async"
              className="ipp-lb-thumb-img"
            />
          );
        },
        controls: () =>
          currentAsset ? (
            <>
              <div className="ipp-lb-counter" aria-live="polite">
                <span>
                  {currentIndex + 1} / {assets.length}
                </span>
                {showUploaderBadges && currentAsset.uploaderName && (
                  <span className="ipp-lb-contributor"> • {currentAsset.uploaderName}</span>
                )}
              </div>
              {showInfo && hasInfo && (
                <div className="ipp-lb-info-pill">
                  {captureDate && <div className="ipp-lb-info-primary">{captureDate}</div>}
                  <div className="ipp-lb-info-meta">
                    {currentAsset.originalFileName && (
                      <span>{currentAsset.originalFileName}</span>
                    )}
                    {durationLabel && <span>{durationLabel}</span>}
                    {showUploaderBadges && currentAsset.uploaderName && (
                      <span>Shared by {currentAsset.uploaderName}</span>
                    )}
                  </div>
                </div>
              )}
            </>
          ) : null,
      }}
    />
  );
}
