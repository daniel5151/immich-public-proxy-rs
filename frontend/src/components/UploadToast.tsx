import type { UploadToastStatus } from '../hooks/useUpload';

interface UploadToastProps {
  isUploading: boolean;
  uploadProgress: { completed: number; total: number };
  processingCount: number;
  uploadStatus: UploadToastStatus | null;
  failedCount: number;
  onCancel: () => void;
  onRetryFailed: () => void;
  onDismiss: () => void;
}

/** Bottom-corner toast reporting upload progress, background processing, and failures with retry. */
export function UploadToast({
  isUploading,
  uploadProgress,
  processingCount,
  uploadStatus,
  failedCount,
  onCancel,
  onRetryFailed,
  onDismiss,
}: UploadToastProps) {
  if (!isUploading && processingCount === 0 && !uploadStatus) return null;

  const pct =
    uploadProgress.total > 0
      ? Math.round((uploadProgress.completed / uploadProgress.total) * 100)
      : 0;

  return (
    <div id="upload-toast" role="status" aria-live="polite">
      {isUploading && (
        <div className="toast-content uploading">
          <span className="loader-small" />
          <div className="toast-text">
            <div className="toast-row">
              <span className="toast-progress">
                Uploading {uploadProgress.completed}/{uploadProgress.total}
              </span>
              <button type="button" className="toast-action-btn" onClick={onCancel}>
                Cancel
              </button>
            </div>
            <div className="toast-progress-track">
              <div className="toast-progress-fill" style={{ width: `${pct}%` }} />
            </div>
            <span className="toast-warning">Keep this tab open until finished</span>
          </div>
        </div>
      )}

      {!isUploading && processingCount > 0 && (
        <div className="toast-content uploading">
          <span className="loader-small" />
          <div className="toast-text">
            <span className="toast-progress">
              Processing {processingCount} {processingCount === 1 ? 'item' : 'items'}…
            </span>
          </div>
        </div>
      )}

      {!isUploading && processingCount === 0 && uploadStatus && (
        <div className={`toast-content ${uploadStatus.type}`}>
          <div className="toast-text">
            <div className="toast-row">
              <span>
                {uploadStatus.type === 'success'
                  ? `✅ ${uploadStatus.message}`
                  : uploadStatus.type === 'partial'
                    ? `⚠️ ${uploadStatus.message}`
                    : `❌ ${uploadStatus.message}`}
              </span>
              <button
                type="button"
                className="toast-close-btn"
                onClick={onDismiss}
                aria-label="Dismiss notification"
              >
                ✕
              </button>
            </div>
            {failedCount > 0 && (
              <button type="button" className="toast-retry-btn" onClick={onRetryFailed}>
                Retry {failedCount} failed
              </button>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
