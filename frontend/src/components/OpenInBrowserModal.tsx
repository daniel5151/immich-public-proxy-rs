import { useState, useEffect } from 'react';
import { buildSafariEscapeUrl } from '../lib/platform';

interface OpenInBrowserModalProps {
  appName: string;
  onClose: () => void;
}

/**
 * Shown when an iOS in-app browser user (Messenger, Facebook, Instagram, etc.)
 * attempts a ZIP archive download that Meta's WKWebView silently swallows.
 */
export function OpenInBrowserModal({ appName, onClose }: OpenInBrowserModalProps) {
  const [copied, setCopied] = useState(false);
  const safariUrl = buildSafariEscapeUrl();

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

  const handleCopyLink = async () => {
    try {
      await navigator.clipboard.writeText(window.location.href);
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    } catch {
      /* clipboard may be restricted */
    }
  };

  return (
    <div className="modal-overlay" onClick={onClose}>
      <div
        className="modal-container save-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="open-browser-title"
        onClick={(e) => e.stopPropagation()}
      >
        <h3 id="open-browser-title" className="modal-title">
          Open in Safari to Download
        </h3>
        <p className="modal-desc">
          {appName}&apos;s built-in browser blocks ZIP downloads on iPhone. Open this album in
          Safari to download everything—or select up to 20 photos at a time to save directly to
          Photos.
        </p>

        {safariUrl && (
          <a href={safariUrl} className="modal-btn-confirm save-primary-btn safari-escape-btn">
            Open in Safari
          </a>
        )}

        <p className="open-browser-tip">
          Or tap <strong>···</strong> in the top-right corner and choose{' '}
          <strong>Open in External Browser</strong>.
        </p>

        <div className="modal-actions">
          <button type="button" className="header-btn" onClick={() => void handleCopyLink()}>
            {copied ? '✓ Link Copied' : 'Copy Link'}
          </button>
          <button type="button" className="header-btn" onClick={onClose}>
            Close
          </button>
        </div>
      </div>
    </div>
  );
}
