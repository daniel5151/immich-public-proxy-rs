import { useEffect } from 'react';
import { getUploaderNameError } from '../lib/validation';

interface SettingsModalProps {
  hasMultipleUploaders: boolean;
  allowUpload: boolean;
  distinctUploaders: string[];
  enabledUploaders: Set<string> | null;
  uploaderCounts: Map<string, number>;
  filteredCount: number;
  totalCount: number;
  uploaderName: string;
  onToggleUploader: (name: string) => void;
  onSelectAllUploaders: () => void;
  onClearAllUploaders: () => void;
  onNameChange: (value: string) => void;
  onNameBlur: () => void;
  onClose: () => void;
}

/** Unified settings modal: uploader filter checkboxes and the uploader-name field. */
export function SettingsModal({
  hasMultipleUploaders,
  allowUpload,
  distinctUploaders,
  enabledUploaders,
  uploaderCounts,
  filteredCount,
  totalCount,
  uploaderName,
  onToggleUploader,
  onSelectAllUploaders,
  onClearAllUploaders,
  onNameChange,
  onNameBlur,
  onClose,
}: SettingsModalProps) {
  const nameError = uploaderName.trim().length > 0 ? getUploaderNameError(uploaderName) : null;

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [onClose]);

  return (
    <div className="modal-overlay" onClick={onClose}>
      <div
        className="modal-container settings-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="settings-modal-title"
        onClick={(e) => e.stopPropagation()}
      >
        <h3 id="settings-modal-title" className="modal-title">Settings</h3>

        {hasMultipleUploaders && (
          <div className="settings-section">
            <div className="settings-section-label">Filter by Uploader</div>
            <div className="filter-list">
              {distinctUploaders.map((name) => (
                <label key={name} className="filter-row">
                  <input
                    type="checkbox"
                    checked={enabledUploaders?.has(name) ?? true}
                    onChange={() => onToggleUploader(name)}
                  />
                  <span className="filter-name">{name}</span>
                  <span className="filter-count">{uploaderCounts.get(name) ?? 0}</span>
                </label>
              ))}
            </div>
            <div className="filter-actions">
              <button type="button" className="filter-link" onClick={onSelectAllUploaders}>
                Select All
              </button>
              <span className="filter-separator">·</span>
              <button type="button" className="filter-link" onClick={onClearAllUploaders}>
                Clear All
              </button>
            </div>
            <div className="filter-summary">
              Showing {filteredCount}/{totalCount}
            </div>
          </div>
        )}

        {allowUpload && (
          <div className="settings-section">
            <div className="settings-section-label">Uploader Name</div>
            <input
              type="text"
              className={`modal-input settings-name-input ${nameError ? 'input-invalid' : ''}`}
              placeholder="Your Name"
              maxLength={64}
              value={uploaderName}
              onChange={(e) => onNameChange(e.target.value)}
              onBlur={onNameBlur}
            />
            {nameError && (
              <div className="modal-field-error" role="alert">
                {nameError}
              </div>
            )}
          </div>
        )}

        <div className="modal-actions">
          <button type="button" className="modal-btn-confirm" onClick={onClose}>
            Done
          </button>
        </div>
      </div>
    </div>
  );
}
