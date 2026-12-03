import type { Ref } from 'react';
import { DEFAULT_PREFERENCES, type Preferences } from './preferences';

export function Settings({ dialogRef, preferences, onChange }: {
  dialogRef: Ref<HTMLDialogElement>;
  preferences: Preferences;
  onChange: (preferences: Preferences) => void;
}) {
  const change = <K extends keyof Preferences>(key: K, value: Preferences[K]) => {
    onChange({ ...preferences, [key]: value });
  };

  return (
    <dialog id="reader-settings" className="settings" ref={dialogRef} aria-labelledby="settings-title">
      <header className="settings-head">
        <h2 id="settings-title">Settings</h2>
        <form method="dialog">
          <button className="button">Done</button>
        </form>
      </header>
      <label className="settings-row">
        Theme
        <select value={preferences.theme} onChange={(event) => change('theme', event.target.value as Preferences['theme'])}>
          <option value="system">System</option>
          <option value="light">Light</option>
          <option value="dark">Dark</option>
          <option value="gruvbox-material-dark-hard">Gruvbox</option>
        </select>
      </label>
      <label className="settings-row">
        Reading font
        <select value={preferences.font} onChange={(event) => change('font', event.target.value as Preferences['font'])}>
          <option value="jetbrains-mono">JetBrains Mono</option>
          <option value="system-sans">System Sans</option>
          <option value="system-serif">System Serif</option>
        </select>
      </label>
      <label className="settings-row">
        Text size
        <select value={preferences.textSize} onChange={(event) => change('textSize', event.target.value as Preferences['textSize'])}>
          <option value="regular">Default</option>
          <option value="large">Large</option>
          <option value="extra-large">Extra large</option>
        </select>
      </label>
      <label className="settings-row">
        Line spacing
        <select value={preferences.lineSpacing} onChange={(event) => change('lineSpacing', event.target.value as Preferences['lineSpacing'])}>
          <option value="regular">Default</option>
          <option value="relaxed">Relaxed</option>
        </select>
      </label>
      <label className="settings-row">
        Show backlinks
        <input type="checkbox" checked={preferences.showBacklinks} onChange={(event) => change('showBacklinks', event.target.checked)} />
      </label>
      <label className="settings-row">
        Show note statistics
        <input type="checkbox" checked={preferences.showStatistics} onChange={(event) => change('showStatistics', event.target.checked)} />
      </label>
      <footer className="settings-foot">
        <button type="button" className="button" onClick={() => onChange(DEFAULT_PREFERENCES)}>Reset settings</button>
      </footer>
    </dialog>
  );
}
