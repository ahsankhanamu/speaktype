import { fireEvent, render, screen } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { afterEach, describe, expect, test, vi } from 'vitest';
import { Search } from '@lucide/svelte';
import Button from './Button.svelte';
import IconButton from './IconButton.svelte';
import Keycap from './Keycap.svelte';
import SecureField from './SecureField.svelte';
import Checkbox from './Checkbox.svelte';
import SearchField from './SearchField.svelte';
import Segmented from './Segmented.svelte';
import ShortcutField from './ShortcutField.svelte';
import Switch from './Switch.svelte';
import TextField from './TextField.svelte';
import { formatShortcut } from './shortcut';

const text = (value: string) => createRawSnippet(() => ({ render: () => `<span>${value}</span>` }));

afterEach(() => vi.useRealTimers());

describe('formatShortcut', () => {
  test('on macOS, orders modifiers ⌃ ⌥ ⇧ ⌘', () => {
    expect(formatShortcut(['Super', 'Control'], 'macos')).toEqual(['⌃', '⌘']);
    expect(formatShortcut(['Shift', 'Super', 'Option', 'k'], 'macos')).toEqual(['⌥', '⇧', '⌘', 'K']);
  });

  test('on macOS, maps Alt to ⌥ and Enter to return', () => {
    expect(formatShortcut(['Alt', 'Enter'], 'macos')).toEqual(['⌥', 'return']);
  });

  test('on Windows and Linux, writes the modifiers out in Ctrl Alt Shift Win order', () => {
    expect(formatShortcut(['Super', 'Control'], 'windows')).toEqual(['Ctrl', 'Win']);
    expect(formatShortcut(['Shift', 'Super', 'Option', 'k'], 'windows')).toEqual(['Alt', 'Shift', 'Win', 'K']);
    expect(formatShortcut(['Control', 'Option', 'K'], 'linux')).toEqual(['Ctrl', 'Alt', 'K']);
    expect(formatShortcut(['Alt', 'F4'], 'windows')).toEqual(['Alt', 'F4']);
  });
});

describe('Keycap', () => {
  test('return renders an svg glyph and no ↩ text', () => {
    const { container } = render(Keycap, { key: 'return' });
    expect(container.querySelector('svg')).not.toBeNull();
    expect(container.textContent).not.toContain('↩');
  });

  test('modifiers render as text', () => {
    render(Keycap, { key: '⌘' });
    expect(screen.getByText('⌘')).toBeTruthy();
  });

  test('escape reads "esc", as on Mac keyboards', () => {
    const { container } = render(Keycap, { key: 'escape' });
    expect(container.textContent?.trim()).toBe('esc');
    expect(container.querySelector('svg')).toBeNull();
  });
});

describe('Button', () => {
  test('a disabled button ignores clicks and is aria-disabled', async () => {
    const onclick = vi.fn();
    render(Button, { children: text('Copy'), disabled: true, onclick });
    const button = screen.getByRole('button');
    await fireEvent.click(button);
    expect(onclick).not.toHaveBeenCalled();
    expect(button.getAttribute('aria-disabled')).toBe('true');
  });

  test('a busy button keeps its label, is aria-busy and ignores clicks', async () => {
    const onclick = vi.fn();
    render(Button, { children: text('Copy'), busy: true, onclick });
    const button = screen.getByRole('button');
    expect(button.getAttribute('aria-busy')).toBe('true');
    expect(screen.getByText('Copy')).toBeTruthy();
    await fireEvent.click(button);
    expect(onclick).not.toHaveBeenCalled();
  });

  test('a destructive button is never the default', () => {
    render(Button, { children: text('Delete'), variant: 'destructive' });
    expect(screen.getByRole('button').classList.contains('is-default')).toBe(false);
  });

  test('shortcut keys render as keycaps (the detected platform — none here — reads them out)', () => {
    const { container } = render(Button, { children: text('Copy'), shortcut: ['Super', 'C'] });
    expect([...container.querySelectorAll('kbd')].map((k) => k.textContent)).toEqual(['Win', 'C']);
  });
});

describe('IconButton', () => {
  test('its accessible name is the label', () => {
    render(IconButton, { label: 'Search', icon: Search });
    expect(screen.getByRole('button', { name: 'Search' })).toBeTruthy();
  });
});

describe('Segmented', () => {
  test('ArrowRight moves the value to the next item', async () => {
    const items = [
      { value: 'timeline', label: 'Timeline' },
      { value: 'result', label: 'Result' },
    ];
    const { component } = render(Segmented, { items, value: 'timeline' });
    const first = screen.getByRole('radio', { name: 'Timeline' });
    first.focus();
    await fireEvent.keyDown(first, { key: 'ArrowRight' });
    expect(screen.getByRole('radio', { name: 'Result' }).getAttribute('aria-checked')).toBe('true');
    expect(component).toBeTruthy();
  });
});

describe('SecureField', () => {
  const field = () => screen.getByLabelText('API key') as HTMLInputElement;

  test('re-masks after 30 s', async () => {
    vi.useFakeTimers();
    render(SecureField, { value: 'sk-1', revealed: true, 'aria-label': 'API key' });
    expect(field().type).toBe('text');
    await vi.advanceTimersByTimeAsync(30_000);
    expect(field().type).toBe('password');
  });

  test('re-masks when the window loses focus', async () => {
    render(SecureField, { value: 'sk-1', revealed: true, 'aria-label': 'API key' });
    await fireEvent.blur(window);
    expect(field().type).toBe('password');
  });

  test('reveal waits for onrequestreveal', async () => {
    const onrequestreveal = vi.fn().mockResolvedValue(false);
    render(SecureField, { value: 'sk-1', revealed: false, onrequestreveal, 'aria-label': 'API key' });
    await fireEvent.click(screen.getByRole('button', { name: 'Show' }));
    expect(onrequestreveal).toHaveBeenCalled();
    expect(field().type).toBe('password');
  });

  test('accepts paste while masked', async () => {
    render(SecureField, { value: '', revealed: false, 'aria-label': 'API key' });
    await fireEvent.input(field(), { target: { value: 'pasted' } });
    expect(field().value).toBe('pasted');
  });
});

describe('ShortcutField', () => {
  test('recording captures a two-modifier shortcut, rendered for the platform', async () => {
    const { component } = render(ShortcutField, { value: [] });
    await fireEvent.click(screen.getByRole('button', { name: 'Record shortcut' }));
    const recorder = screen.getByRole('button', { name: /press a shortcut/i });
    await fireEvent.keyDown(recorder, { key: '˚', code: 'KeyK', altKey: true, metaKey: true });
    expect([...document.querySelectorAll('kbd')].map((k) => k.textContent)).toEqual(['Alt', 'Win', 'K']);
    expect(component).toBeTruthy();
  });

  test('modifier-only presses keep recording', async () => {
    render(ShortcutField, { value: [] });
    await fireEvent.click(screen.getByRole('button', { name: 'Record shortcut' }));
    const recorder = screen.getByRole('button', { name: /press a shortcut/i });
    await fireEvent.keyDown(recorder, { key: 'Meta', code: 'MetaLeft', metaKey: true });
    expect(screen.getByRole('button', { name: /press a shortcut/i })).toBeTruthy();
  });

  test('two modifiers released together record a modifier-only chord', async () => {
    const { component } = render(ShortcutField, { value: [] });
    await fireEvent.click(screen.getByRole('button', { name: 'Record shortcut' }));
    await fireEvent.keyDown(window, { key: 'Meta', code: 'MetaLeft', metaKey: true });
    await fireEvent.keyDown(window, { key: 'Control', code: 'ControlLeft', metaKey: true, ctrlKey: true });
    await fireEvent.keyUp(window, { key: 'Meta', code: 'MetaLeft', ctrlKey: true });
    expect(screen.getByRole('button', { name: /press a shortcut/i })).toBeTruthy();
    await fireEvent.keyUp(window, { key: 'Control', code: 'ControlLeft' });
    expect([...document.querySelectorAll('kbd')].map((k) => k.textContent)).toEqual(['Ctrl', 'Win']);
    expect(component).toBeTruthy();
  });

  test('one modifier alone is not a shortcut', async () => {
    render(ShortcutField, { value: [] });
    await fireEvent.click(screen.getByRole('button', { name: 'Record shortcut' }));
    await fireEvent.keyDown(window, { key: 'Alt', code: 'AltLeft', altKey: true });
    await fireEvent.keyUp(window, { key: 'Alt', code: 'AltLeft' });
    expect(screen.getByRole('button', { name: /press a shortcut/i })).toBeTruthy();
    expect(document.querySelectorAll('kbd').length).toBe(0);
  });

  test('Escape cancels a chord in progress', async () => {
    render(ShortcutField, { value: ['F9'] });
    await fireEvent.click(screen.getByRole('button', { name: 'Record shortcut' }));
    await fireEvent.keyDown(window, { key: 'Meta', code: 'MetaLeft', metaKey: true });
    await fireEvent.keyDown(window, { key: 'Escape', code: 'Escape', metaKey: true });
    expect(screen.queryByRole('button', { name: /press a shortcut/i })).toBeNull();
    expect([...document.querySelectorAll('kbd')].map((k) => k.textContent)).toEqual(['F9']);
  });

  test('Escape cancels recording and the clear button empties the value', async () => {
    render(ShortcutField, { value: ['Super', 'K'] });
    await fireEvent.click(screen.getByRole('button', { name: 'Record shortcut' }));
    await fireEvent.keyDown(screen.getByRole('button', { name: /press a shortcut/i }), { key: 'Escape', code: 'Escape' });
    expect(document.querySelectorAll('kbd').length).toBe(2);
    await fireEvent.click(screen.getByRole('button', { name: 'Clear shortcut' }));
    expect(document.querySelectorAll('kbd').length).toBe(0);
  });

  test('a conflict is announced under the field', () => {
    render(ShortcutField, { value: ['Option', 'Super', 'S'], conflict: 'Already used for screenshots' });
    expect(screen.getByText('Already used for screenshots')).toBeTruthy();
  });
});

describe('toggles and fields', () => {
  test('a switch toggles on click', async () => {
    render(Switch, { checked: false, label: 'Launch at login' });
    const toggle = screen.getByRole('switch', { name: 'Launch at login' });
    await fireEvent.click(toggle);
    expect(toggle.getAttribute('aria-checked')).toBe('true');
  });

  test('clicking a mixed checkbox checks it', async () => {
    render(Checkbox, { checked: 'mixed', label: 'Everything' });
    const box = screen.getByRole('checkbox', { name: 'Everything' });
    expect(box.getAttribute('aria-checked')).toBe('mixed');
    await fireEvent.click(box);
    expect(box.getAttribute('aria-checked')).toBe('true');
  });

  test('a text field links its error message', () => {
    render(TextField, { value: '~/missing', error: "That folder doesn't exist", 'aria-label': 'Folder' });
    const input = screen.getByLabelText('Folder');
    expect(input.getAttribute('aria-invalid')).toBe('true');
    expect(document.getElementById(input.getAttribute('aria-describedby')!)!.textContent).toBe("That folder doesn't exist");
  });

  test('the search field clears itself', async () => {
    render(SearchField, { value: 'port' });
    await fireEvent.click(screen.getByRole('button', { name: 'Clear search' }));
    expect((screen.getByRole('searchbox') as HTMLInputElement).value).toBe('');
  });
});
