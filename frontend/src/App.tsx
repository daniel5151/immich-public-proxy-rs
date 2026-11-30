import { useState, useEffect, useCallback } from 'react';
import type { ShareDetails } from './types/generated/ShareDetails';
import type { ApiError } from './types/generated/ApiError';
import { HomePage } from './pages/HomePage';
import { PasswordPage } from './pages/PasswordPage';
import { GalleryPage } from './pages/GalleryPage';

function extractShareKey(): string {
  const parts = window.location.pathname.split('/').filter(Boolean);
  if ((parts[0] === 'share' || parts[0] === 's') && parts[1]) {
    return parts[1];
  }
  return '';
}

function readBootstrappedShare(expectedKey: string): ShareDetails | null {
  if (!expectedKey) return null;
  const el = document.getElementById('__IPP_DATA__');
  if (!el?.textContent) return null;
  try {
    const parsed = JSON.parse(el.textContent) as ShareDetails;
    if (parsed && parsed.requestKey === expectedKey) {
      return parsed;
    }
  } catch {
    // Fall back to API fetch if malformed.
  }
  return null;
}

export default function App() {
  const [shareKey] = useState<string>(extractShareKey);
  const [details, setDetails] = useState<ShareDetails | null>(() =>
    readBootstrappedShare(shareKey),
  );
  const [loading, setLoading] = useState<boolean>(
    () => Boolean(shareKey) && details === null,
  );
  const [error, setError] = useState<string | null>(null);
  const [reloadTick, setReloadTick] = useState(0);

  const loadDetails = useCallback(() => {
    setDetails(null);
    setError(null);
    setLoading(true);
    setReloadTick((n) => n + 1);
  }, []);

  useEffect(() => {
    if (!shareKey) return;
    // Skip initial fetch if SSR bootstrap already hydrated this share.
    if (reloadTick === 0 && details !== null) return;

    let active = true;
    const fetchDetails = async () => {
      try {
        const res = await fetch(`/api/share/${encodeURIComponent(shareKey)}`);
        if (!active) return;
        if (!res.ok) {
          const errData: Partial<ApiError> = await res.json().catch(() => ({}));
          if (res.status === 429 && errData.retryAfter) {
            throw new Error(`Too many requests. Please wait ${errData.retryAfter}s and try again.`);
          }
          throw new Error(errData.error || `Failed to load share (${res.status})`);
        }
        const data: ShareDetails = await res.json();
        setDetails(data);
        setError(null);
      } catch (e) {
        if (active) {
          const message = e instanceof Error ? e.message : 'Failed to load share details';
          setError(message);
        }
      } finally {
        if (active) {
          setLoading(false);
        }
      }
    };

    void fetchDetails();
    return () => {
      active = false;
    };
  }, [shareKey, reloadTick]); // eslint-disable-line react-hooks/exhaustive-deps

  if (!shareKey) {
    return <HomePage />;
  }

  if (loading) {
    return (
      <div className="fullpage-center">
        <span className="loader" />
      </div>
    );
  }

  if (error) {
    return (
      <main className="fullpage-center">
        <div className="status-card">
          <div className="status-card-icon" aria-hidden="true">
            <svg width="32" height="32" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round">
              <circle cx="12" cy="12" r="10" />
              <line x1="12" y1="8" x2="12" y2="12" />
              <line x1="12" y1="16" x2="12.01" y2="16" />
            </svg>
          </div>
          <h1 className="status-card-title">Unable to open share</h1>
          <p className="status-card-desc">{error}</p>
          <button type="button" className="modal-btn-confirm" onClick={loadDetails}>
            Try again
          </button>
        </div>
      </main>
    );
  }

  if (details?.passwordRequired) {
    return <PasswordPage shareKey={shareKey} onUnlocked={loadDetails} />;
  }

  if (details) {
    return <GalleryPage details={details} />;
  }

  return (
    <main className="fullpage-center">
      <div className="status-card">
        <h1 className="status-card-title">Invalid share link</h1>
        <p className="status-card-desc">This share link may have expired or been removed.</p>
      </div>
    </main>
  );
}
