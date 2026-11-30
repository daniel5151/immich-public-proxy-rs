import { useEffect } from 'react';
import { getUploaderNameError } from '../lib/validation';

interface NameModalProps {
  uploaderName: string;
  onNameChange: (value: string) => void;
  onConfirm: (e: React.FormEvent) => void;
  onCancel: () => void;
}

/** Prompt for the uploader's name before initiating an upload. */
export function NameModal({ uploaderName, onNameChange, onConfirm, onCancel }: NameModalProps) {
  const validationError = uploaderName.length > 0 ? getUploaderNameError(uploaderName) : null;
  const isValid = getUploaderNameError(uploaderName) === null;

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onCancel();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [onCancel]);

  return (
    <div className="modal-overlay" onClick={onCancel}>
      <div
        className="modal-container"
        role="dialog"
        aria-modal="true"
        aria-labelledby="name-modal-title"
        onClick={(e) => e.stopPropagation()}
      >
        <h3 id="name-modal-title" className="modal-title">Uploader Name</h3>
        <p className="modal-desc">Please enter your name to attribute your uploaded photos.</p>
        <form onSubmit={onConfirm}>
          <input
            type="text"
            className={`modal-input ${validationError ? 'input-invalid' : ''}`}
            placeholder="Your Name"
            value={uploaderName}
            maxLength={64}
            required
            autoFocus
            onChange={(e) => onNameChange(e.target.value)}
          />
          {validationError && (
            <div className="modal-field-error" role="alert">
              {validationError}
            </div>
          )}
          <div className="modal-actions">
            <button type="button" className="header-btn" onClick={onCancel}>
              Cancel
            </button>
            <button type="submit" className="modal-btn-confirm" disabled={!isValid}>
              Confirm
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
