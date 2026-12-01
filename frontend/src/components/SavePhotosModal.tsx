import { useEffect } from 'react';
import type { SafeAsset } from '../types/generated/SafeAsset';
import type { MobileSaveState } from '../hooks/useMobileSave';
import { buildSafariEscapeUrl, detectInAppBrowser, isIOS, isIOSInAppBrowser } from '../lib/platform';

interface SavePhotosModalProps {
  state: MobileSaveState;
  onTriggerShare: () => void;
  onFallbackDownload: (assets: SafeAsset[]) => void;
  onOpenInBrowserFallback: () => void;
  onClose: () => void;
}

function itemCountLabel(assets: SafeAsset[]): { noun: string; iosHint: string } {
  const count = assets.length;
  const allVideos = assets.every((a) => a.type === 'VIDEO');
  const allImages = assets.every((a) => a.type !== 'VIDEO');
  if (allVideos) {
    return {
      noun: count === 1 ? '1 Video' : `${count} Videos`,
      iosHint: count === 1 ? 'Save Video' : `Save ${count} Videos`,
    };
  }
  if (allImages) {
    return {
      noun: count === 1 ? '1 Photo' : `${count} Photos`,
      iosHint: count === 1 ? 'Save Image' : `Save ${count} Images`,
    };
  }
  return {
    noun: `${count} Items`,
    iosHint: `Save ${count} Items`,
  };
}

export function SavePhotosModal({
  state,
  onTriggerShare,
  onFallbackDownload,
  onOpenInBrowserFallback,
  onClose,
}: SavePhotosModalProps) {
  const ios = isIOS();
  const inIOSInApp = isIOSInAppBrowser();
  const appName = detectInAppBrowser();
  const safariUrl = buildSafariEscapeUrl();

  useEffect(() => {
    if (state.phase === 'idle') return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [state.phase, onClose]);

  if (state.phase === 'idle') return null;

  return (
    <div className="modal-overlay" onClick={onClose}>
      <div
        className="modal-container save-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="save-modal-title"
        onClick={(e) => e.stopPropagation()}
      >
        {state.phase === 'preparing' && (
          <>
            <h3 id="save-modal-title" className="modal-title">
              Preparing {state.total === 1 ? 'File' : 'Photos'}…
            </h3>
            <p className="modal-desc">
              Downloading {state.completed} of {state.total} so you can save directly to your
              device.
            </p>
            <div className="save-progress-track">
              <div
                className="save-progress-fill"
                style={{
                  width: `${state.total > 0 ? Math.round((state.completed / state.total) * 100) : 0}%`,
                }}
              />
            </div>
            <div className="modal-actions">
              <button type="button" className="header-btn" onClick={onClose}>
                Cancel
              </button>
            </div>
          </>
        )}

        {state.phase === 'ready' && (() => {
          const { noun, iosHint } = itemCountLabel(state.assets);
          return (
            <>
              <h3 id="save-modal-title" className="modal-title">
                Ready to Save
              </h3>
              <p className="modal-desc">
                {ios ? (
                  <>
                    Tap below, then choose <strong>{iosHint}</strong> in the iOS share sheet to save
                    directly to your Photos app.
                  </>
                ) : (
                  <>Tap below to save or share {noun.toLowerCase()}.</>
                )}
              </p>

              {state.shareError && (
                <div className="password-error save-modal-error" role="alert">
                  {state.shareError}
                  {inIOSInApp && appName && (
                    <span>
                      {' '}
                      Try opening this link in Safari instead of {appName}.
                    </span>
                  )}
                </div>
              )}

              <button
                type="button"
                className="modal-btn-confirm save-primary-btn"
                onClick={onTriggerShare}
              >
                Save {noun}
              </button>

              <div className="save-secondary-actions">
                {inIOSInApp ? (
                  safariUrl ? (
                    <a href={safariUrl} className="filter-link">
                      Open in Safari instead
                    </a>
                  ) : (
                    <button
                      type="button"
                      className="filter-link"
                      onClick={onOpenInBrowserFallback}
                    >
                      Open in Safari instead
                    </button>
                  )
                ) : (
                  <button
                    type="button"
                    className="filter-link"
                    onClick={() => {
                      const assets = state.assets;
                      onClose();
                      onFallbackDownload(assets);
                    }}
                  >
                    {state.assets.length === 1
                      ? 'Download original file instead'
                      : 'Download as ZIP instead'}
                  </button>
                )}
                <button type="button" className="filter-link save-cancel-link" onClick={onClose}>
                  Close
                </button>
              </div>
            </>
          );
        })()}

        {(state.phase === 'too_large' || state.phase === 'error') && (
          <>
            <h3 id="save-modal-title" className="modal-title">
              {state.phase === 'too_large' ? 'Download as ZIP Instead' : 'Could Not Prepare Files'}
            </h3>
            <p className="modal-desc">
              {state.phase === 'too_large' ? state.reason : state.message}
            </p>
            <div className="modal-actions">
              <button type="button" className="header-btn" onClick={onClose}>
                Close
              </button>
              {inIOSInApp ? (
                <button
                  type="button"
                  className="modal-btn-confirm"
                  onClick={() => {
                    onClose();
                    onOpenInBrowserFallback();
                  }}
                >
                  Open in Safari
                </button>
              ) : (
                <button
                  type="button"
                  className="modal-btn-confirm"
                  onClick={() => {
                    const assets = state.assets;
                    onClose();
                    onFallbackDownload(assets);
                  }}
                >
                  {state.assets.length === 1 ? 'Download File' : 'Download ZIP'}
                </button>
              )}
            </div>
          </>
        )}
      </div>
    </div>
  );
}
