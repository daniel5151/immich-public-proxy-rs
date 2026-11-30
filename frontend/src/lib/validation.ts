/**
 * Validates an uploader name using the exact same rules enforced by the Rust
 * backend (`security::validate_uploader_name`): non-empty after trim, <= 64
 * Unicode characters, no `/` or `\` path separators, and no control characters.
 */
export function getUploaderNameError(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return 'Please enter your name.';
  if (Array.from(trimmed).length > 64) return 'Name must be 64 characters or fewer.';
  if (/[/\\]/.test(trimmed)) return 'Name cannot contain / or \\ characters.';
  // eslint-disable-next-line no-control-regex
  if (/[\x00-\x1F\x7F]/.test(trimmed)) return 'Name contains invalid control characters.';
  return null;
}
