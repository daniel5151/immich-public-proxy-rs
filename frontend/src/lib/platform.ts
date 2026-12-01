/** Detects iOS (iPhone, iPad, iPod, and iPadOS desktop-mode Safari). */
export function isIOS(): boolean {
  if (typeof navigator === 'undefined') return false;
  const ua = navigator.userAgent || '';
  return (
    /iP(hone|ad|od)/i.test(ua) ||
    (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1)
  );
}

export function isAndroid(): boolean {
  if (typeof navigator === 'undefined') return false;
  return /Android/i.test(navigator.userAgent || '');
}

export function isMobileBrowser(): boolean {
  return isIOS() || isAndroid();
}

/**
 * Detects restricted social/chat in-app browsers whose WebViews block or
 * silently drop `Content-Disposition: attachment` archive downloads.
 * Returns a human-friendly app name, or `null` for standard browsers.
 */
export function detectInAppBrowser(): string | null {
  if (typeof navigator === 'undefined') return null;
  const ua = navigator.userAgent || '';
  if (/FBAN\/Messenger|MessengerForiOS|MessengerLite|FB_IAB\/MESSENGER|\bOrca\b/i.test(ua)) {
    return 'Messenger';
  }
  if (/Instagram/i.test(ua)) {
    return 'Instagram';
  }
  if (/FBAN|FBAV|FBIOS|FB_IAB/i.test(ua)) {
    return 'Facebook';
  }
  if (/BytedanceWebview|Musical_ly|TikTok/i.test(ua)) {
    return 'TikTok';
  }
  if (/Snapchat/i.test(ua)) {
    return 'Snapchat';
  }
  if (/Line\//i.test(ua)) {
    return 'LINE';
  }
  return null;
}

/** True when running inside an iOS in-app WKWebView (Messenger, FB, IG, etc.). */
export function isIOSInAppBrowser(): boolean {
  return isIOS() && detectInAppBrowser() !== null;
}

let cachedFileShareSupport: boolean | null = null;

/**
 * Checks whether the current browser supports sharing `File[]` via the
 * Web Share API (iOS Safari 15+, iOS WKWebView 15+, Android Chrome).
 */
export function supportsFileShare(): boolean {
  if (cachedFileShareSupport !== null) return cachedFileShareSupport;
  if (
    typeof navigator === 'undefined' ||
    typeof navigator.share !== 'function' ||
    typeof navigator.canShare !== 'function' ||
    typeof File === 'undefined'
  ) {
    cachedFileShareSupport = false;
    return false;
  }
  try {
    const probe = new File([new Uint8Array([0])], 'probe.jpg', { type: 'image/jpeg' });
    cachedFileShareSupport = navigator.canShare({ files: [probe] });
  } catch {
    cachedFileShareSupport = false;
  }
  return cachedFileShareSupport;
}

/**
 * Builds an iOS 17+ `x-safari-https://` URL to break out of an in-app browser
 * into native Safari. Returns `null` if the current URL is not HTTPS.
 */
export function buildSafariEscapeUrl(href?: string): string | null {
  const url = href ?? (typeof window !== 'undefined' ? window.location.href : '');
  if (!url.startsWith('https://')) return null;
  return `x-safari-https://${url.slice('https://'.length)}`;
}
