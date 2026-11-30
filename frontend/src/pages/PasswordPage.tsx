import { useState, useEffect, useRef } from 'react';
import type { UnlockRequest } from '../types/generated/UnlockRequest';
import type { UnlockResponse } from '../types/generated/UnlockResponse';

interface PasswordPageProps {
  shareKey: string;
  onUnlocked: () => void;
}

export function PasswordPage({ shareKey, onUnlocked }: PasswordPageProps) {
  const [password, setPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [cooldown, setCooldown] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (cooldown <= 0) return;
    const id = setInterval(() => {
      setCooldown((prev) => (prev <= 1 ? 0 : prev - 1));
    }, 1000);
    return () => clearInterval(id);
  }, [cooldown]);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (submitting || cooldown > 0 || !password) return;

    setSubmitting(true);
    setError(null);

    try {
      const body: UnlockRequest = { password };
      const res = await fetch(`/api/share/${encodeURIComponent(shareKey)}/unlock`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(body),
      });

      const data: Partial<UnlockResponse> = await res.json().catch(() => ({}));
      if (res.ok && data.ok) {
        onUnlocked();
        return;
      }

      if (res.status === 429 && data.retryAfter) {
        setCooldown(data.retryAfter);
        setError(data.error || `Too many attempts. Please wait ${data.retryAfter}s.`);
      } else {
        setError(data.error || 'Incorrect password. Please try again.');
        setPassword('');
        requestAnimationFrame(() => inputRef.current?.focus());
      }
    } catch {
      setError('Network error. Please try again.');
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <main className="fullpage-center">
      <div className="status-card password-card">
        <div className="status-card-icon" aria-hidden="true">
          <svg width="28" height="28" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round">
            <rect x="3" y="11" width="18" height="11" rx="2" ry="2" />
            <path d="M7 11V7a5 5 0 0 1 10 0v4" />
          </svg>
        </div>
        <h1 className="status-card-title">Password Required</h1>
        <p className="status-card-desc">Enter the password to view this shared album.</p>

        <form id="unlock" className="password-form" onSubmit={handleSubmit}>
          <div className="password-input-wrap">
            <input
              ref={inputRef}
              type={showPassword ? 'text' : 'password'}
              name="password"
              className="modal-input password-input"
              placeholder="Password"
              aria-label="Password"
              autoComplete="current-password"
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              disabled={submitting || cooldown > 0}
              required
              autoFocus
            />
            <button
              type="button"
              className="password-toggle-btn"
              onClick={() => setShowPassword((v) => !v)}
              aria-label={showPassword ? 'Hide password' : 'Show password'}
              tabIndex={-1}
            >
              {showPassword ? (
                <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                  <path d="M17.94 17.94A10.07 10.07 0 0 1 12 20c-7 0-11-8-11-8a18.45 18.45 0 0 1 5.06-5.94" />
                  <path d="M9.9 4.24A9.12 9.12 0 0 1 12 4c7 0 11 8 11 8a18.5 18.5 0 0 1-2.16 3.19" />
                  <line x1="1" y1="1" x2="23" y2="23" />
                </svg>
              ) : (
                <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                  <path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z" />
                  <circle cx="12" cy="12" r="3" />
                </svg>
              )}
            </button>
          </div>

          {error && (
            <div className="password-error" role="alert">
              {cooldown > 0 ? `Too many attempts. Try again in ${cooldown}s.` : error}
            </div>
          )}

          <button
            type="submit"
            className="modal-btn-confirm password-submit"
            disabled={submitting || cooldown > 0 || !password}
          >
            {submitting ? (
              <span className="password-submit-inner">
                <span className="loader-small" />
                <span>Unlocking…</span>
              </span>
            ) : cooldown > 0 ? (
              `Wait ${cooldown}s`
            ) : (
              'Unlock'
            )}
          </button>
        </form>
      </div>
    </main>
  );
}
