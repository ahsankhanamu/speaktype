/** The platform shortcuts render for; macOS keeps its glyphs, everything
 * else writes the modifiers out. */
export type ShortcutPlatform = 'macos' | 'windows' | 'linux' | 'unknown';

/** The platform the UI is running on, from the environment. The widget app
 * re-exports this from its `format.ts` so both sides detect alike. */
export function detectPlatform(): ShortcutPlatform {
  const platform = typeof navigator !== 'undefined' ? navigator.platform || '' : '';
  const ua = typeof navigator !== 'undefined' ? navigator.userAgent || '' : '';
  if (/Mac|iPhone|iPad|iPod/.test(platform) || /Mac OS X/.test(ua)) return 'macos';
  if (/Win/.test(platform) || /Windows/.test(ua)) return 'windows';
  if (/Linux/.test(platform) || /Linux/.test(ua)) return 'linux';
  return 'unknown';
}

const SYMBOLS: Record<string, string> = { Control: '⌃', Option: '⌥', Alt: '⌥', Shift: '⇧', Super: '⌘' };
const PC_LABELS: Record<string, string> = { Control: 'Ctrl', Option: 'Alt', Alt: 'Alt', Shift: 'Shift', Super: 'Win' };
const NAMED: Record<string, string> = { Enter: 'return', Return: 'return', Backspace: 'delete', Delete: 'delete', Tab: 'tab', Escape: 'escape' };
const MODIFIER_ORDER = '⌃⌥⇧⌘';
const PC_MODIFIER_ORDER = ['Ctrl', 'Alt', 'Shift', 'Win'];

const rank = (key: string) => MODIFIER_ORDER.indexOf(key);
const pcRank = (key: string) => PC_MODIFIER_ORDER.indexOf(key);

export function formatShortcut(keys: string[], platform: ShortcutPlatform = detectPlatform()): string[] {
  if (platform === 'macos') {
    const display = keys.map((key) => SYMBOLS[key] ?? NAMED[key] ?? (key.length === 1 ? key.toUpperCase() : key));
    const modifiers = display.filter((key) => rank(key) >= 0).sort((a, b) => rank(a) - rank(b));
    return [...modifiers, ...display.filter((key) => rank(key) < 0)];
  }
  // Windows and Linux have no glyphs: the modifiers read Ctrl, Alt, Shift, Win.
  const display = keys.map((key) => PC_LABELS[key] ?? NAMED[key] ?? (key.length === 1 ? key.toUpperCase() : key));
  const modifiers = display.filter((key) => pcRank(key) >= 0).sort((a, b) => pcRank(a) - pcRank(b));
  return [...modifiers, ...display.filter((key) => pcRank(key) < 0)];
}
