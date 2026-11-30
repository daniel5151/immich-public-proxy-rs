import { memo } from 'react';
import type { RefObject } from 'react';
import { thumbHashToDataURL } from 'thumbhash';
import type { SafeAsset } from '../types/generated/SafeAsset';
import type { DateGroup } from '../types';
import { formatDurationMs } from '../lib/format';

const thumbhashUrlCache = new Map<string, string>();
function getThumbhashUrl(base64: string): string {
  let url = thumbhashUrlCache.get(base64);
  if (!url) {
    const binary = atob(base64);
    const hash = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) hash[i] = binary.charCodeAt(i);
    url = thumbHashToDataURL(hash);
    thumbhashUrlCache.set(base64, url);
  }
  return url;
}

interface AssetTileProps {
  asset: SafeAsset;
  globalIndex: number;
  realKey: string;
  allowDownload: boolean;
  showUploaderBadges: boolean;
  isSelected: boolean;
  hasActiveSelection: boolean;
  loadedAssetsRef: RefObject<Set<string>>;
  onToggleAsset: (id: string, index?: number, shiftKey?: boolean) => void;
  onOpenAsset: (assetId: string) => void;
}

const AssetTile = memo(function AssetTile({
  asset,
  globalIndex,
  realKey,
  allowDownload,
  showUploaderBadges,
  isSelected,
  hasActiveSelection,
  loadedAssetsRef,
  onToggleAsset,
  onOpenAsset,
}: AssetTileProps) {
  const isVideo = asset.type === 'VIDEO';
  const durationLabel = isVideo ? formatDurationMs(asset.durationMs) : null;
  const aspect = asset.ratio || 4 / 3;
  const flexBasis = `${250 * aspect}px`;

  return (
    <div
      className={`tile-wrapper ${isSelected ? 'selected' : ''} ${asset.thumbhash ? 'has-thumbhash' : ''}`}
      ref={(el) => {
        if (el && loadedAssetsRef.current.has(asset.id)) el.classList.add('loaded');
      }}
      style={
        {
          flexBasis,
          flexGrow: aspect,
          ...(asset.thumbhash
            ? { '--thumbhash-url': `url(${getThumbhashUrl(asset.thumbhash)})` }
            : {}),
        } as React.CSSProperties
      }
    >
      {allowDownload && (
        <button
          type="button"
          className="tile-selector"
          aria-label={isSelected ? 'Deselect item' : 'Select item'}
          aria-pressed={isSelected}
          onClick={(e) => {
            e.stopPropagation();
            e.preventDefault();
            onToggleAsset(asset.id, globalIndex, e.shiftKey);
          }}
        >
          <span className="check-icon" />
        </button>
      )}
      <a
        className="gallery-item"
        data-index={globalIndex}
        data-asset-id={asset.id}
        href={`#slide=${encodeURIComponent(asset.id)}`}
        onClick={(e) => {
          e.preventDefault();
          if (allowDownload && hasActiveSelection) {
            e.stopPropagation();
            onToggleAsset(asset.id, globalIndex, e.shiftKey);
            return;
          }
          onOpenAsset(asset.id);
        }}
      >
        <img
          loading="lazy"
          decoding="async"
          src={`/share/photo/${realKey}/${asset.id}/thumbnail`}
          alt=""
          onLoad={(e) => {
            loadedAssetsRef.current.add(asset.id);
            const wrapper = (e.target as HTMLElement).closest('.tile-wrapper');
            if (wrapper) wrapper.classList.add('loaded');
          }}
        />
        {showUploaderBadges && asset.uploaderName && (
          <div className={`uploader-badge ${asset.uploaderIsFallback ? 'using-owner-data' : ''}`}>
            {asset.uploaderName}
          </div>
        )}
        {isVideo && <div className="play-icon" aria-hidden="true" />}
        {durationLabel && <div className="video-duration-badge">{durationLabel}</div>}
      </a>
    </div>
  );
});

interface GalleryGridProps {
  containerRef: RefObject<HTMLDivElement | null>;
  groups: DateGroup[];
  displayCount: number;
  realKey: string;
  allowDownload: boolean;
  showUploaderBadges: boolean;
  selectedAssets: Set<string>;
  loadedAssetsRef: RefObject<Set<string>>;
  dateGroupRefs: RefObject<Map<string, HTMLDivElement>>;
  getGroupSelectionStatus: (groupItems: { asset: SafeAsset }[]) => boolean;
  onToggleGroup: (groupItems: { asset: SafeAsset }[]) => void;
  onToggleAsset: (id: string, index?: number, shiftKey?: boolean) => void;
  onOpenAsset: (assetId: string) => void;
}

export function GalleryGrid({
  containerRef,
  groups,
  displayCount,
  realKey,
  allowDownload,
  showUploaderBadges,
  selectedAssets,
  loadedAssetsRef,
  dateGroupRefs,
  getGroupSelectionStatus,
  onToggleGroup,
  onToggleAsset,
  onOpenAsset,
}: GalleryGridProps) {
  const hasActiveSelection = selectedAssets.size > 0;

  return (
    <div id="lightgallery" ref={containerRef}>
      {groups.map((group) => {
        const groupStartIndex = group.items[0].globalIndex;
        if (displayCount <= groupStartIndex) return null;

        const isGroupSelected = allowDownload && getGroupSelectionStatus(group.items);
        const visibleGroupItems = group.items.filter((item) => item.globalIndex < displayCount);

        return (
          <div
            key={group.label}
            className="gallery-date-group"
            ref={(el) => {
              if (el) dateGroupRefs.current.set(group.label, el);
              else dateGroupRefs.current.delete(group.label);
            }}
          >
            <div className="gallery-date-header">
              <span className="date-label">{group.label}</span>
              {allowDownload && (
                <button
                  type="button"
                  className={`date-selector ${isGroupSelected ? 'selected' : ''}`}
                  aria-label={
                    isGroupSelected
                      ? `Deselect all from ${group.label}`
                      : `Select all from ${group.label}`
                  }
                  aria-pressed={isGroupSelected}
                  onClick={() => onToggleGroup(group.items)}
                >
                  <span className="check-icon" />
                </button>
              )}
            </div>

            <div className="gallery-date-items">
              {visibleGroupItems.map(({ globalIndex, asset }) => (
                <AssetTile
                  key={asset.id}
                  asset={asset}
                  globalIndex={globalIndex}
                  realKey={realKey}
                  allowDownload={allowDownload}
                  showUploaderBadges={showUploaderBadges}
                  isSelected={allowDownload && selectedAssets.has(asset.id)}
                  hasActiveSelection={hasActiveSelection}
                  loadedAssetsRef={loadedAssetsRef}
                  onToggleAsset={onToggleAsset}
                  onOpenAsset={onOpenAsset}
                />
              ))}
            </div>
          </div>
        );
      })}
    </div>
  );
}
