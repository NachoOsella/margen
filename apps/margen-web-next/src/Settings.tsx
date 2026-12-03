// The reader's only dialog: theme, reading font, text size, line spacing, note sections and
// per-role colors. Loaded on first use; the build's boot script applies the same preferences before
// the first paint (see theme.ts).
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Modal, Segmented, type Segment } from './Dialog';
import {
  DEFAULT_PREFERENCES,
  PRESETS,
  ROLES,
  resolvePreset,
  roleColor,
  roleContrast,
  type Font,
  type LineSpacing,
  type Preferences,
  type PresetId,
  type TextSize,
  type ThemeId,
} from './theme';

type Props = { preferences: Preferences; onChange: (patch: Partial<Preferences>) => void; onClose: () => void };

const PRESET_NAMES: Record<PresetId, string> = {
  'obsidian-light': 'Light',
  'obsidian-dark': 'Dark',
  'gruvbox-material-dark-hard': 'Gruvbox',
};

// The published theme ids, so a stored choice keeps working.
const THEME_VALUE: Record<PresetId, ThemeId> = {
  'obsidian-light': 'light',
  'obsidian-dark': 'dark',
  'gruvbox-material-dark-hard': 'gruvbox-material-dark-hard',
};

const FONT_OPTIONS: { value: Font; label: string }[] = [
  { value: 'jetbrains-mono', label: 'JetBrains Mono' },
  { value: 'system-sans', label: 'System Sans' },
  { value: 'system-serif', label: 'System Serif' },
];

const SIZE_OPTIONS: Segment<TextSize>[] = [
  { value: 'regular', name: 'Default', label: <span className="scale-a scale-regular">A</span> },
  { value: 'large', name: 'Large', label: <span className="scale-a scale-large">A</span> },
  { value: 'extra-large', name: 'Extra large', label: <span className="scale-a scale-extra-large">A</span> },
];

const SPACING_OPTIONS: Segment<LineSpacing>[] = [
  { value: 'regular', label: 'Default' },
  { value: 'relaxed', label: 'Relaxed' },
];

function Swatch({ preset }: { preset: PresetId }) {
  const tokens = PRESETS[preset].tokens;
  return (
    <span className="swatch" aria-hidden="true" style={{ background: tokens['--bg-primary'], borderColor: tokens['--border-strong'] }}>
      <span style={{ background: tokens['--text-normal'] }} />
      <span style={{ background: tokens['--accent'] }} />
    </span>
  );
}

const THEME_OPTIONS: Segment<ThemeId>[] = [
  {
    value: 'system',
    label: (
      <>
        <span className="swatch swatch-split" aria-hidden="true">
          <Swatch preset="obsidian-light" />
          <Swatch preset="obsidian-dark" />
        </span>
        System
      </>
    ),
  },
  ...(['obsidian-light', 'obsidian-dark', 'gruvbox-material-dark-hard'] as PresetId[]).map((preset) => ({
    value: THEME_VALUE[preset] as ThemeId,
    label: (
      <>
        <Swatch preset={preset} />
        {PRESET_NAMES[preset]}
      </>
    ),
  })),
];

const GROUPS = [...new Set(ROLES.map((role) => role.group))];
const DARK_QUERY = '(prefers-color-scheme: dark)';

export default function Settings({ preferences, onChange, onClose }: Props) {
  const [systemDark, setSystemDark] = useState(() => window.matchMedia(DARK_QUERY).matches);
  const first = useRef<HTMLDivElement>(null);

  // Focus starts on the chosen theme, the control a reader most likely came for.
  useLayoutEffect(() => {
    first.current?.querySelector<HTMLElement>('[aria-checked="true"]')?.focus();
  }, []);

  useEffect(() => {
    const media = window.matchMedia(DARK_QUERY);
    const update = () => setSystemDark(media.matches);
    media.addEventListener('change', update);
    return () => media.removeEventListener('change', update);
  }, []);

  const preset = resolvePreset(preferences.theme, systemDark);
  const overrides = preferences.colors[preset] ?? {};
  const edited = Object.keys(overrides).length;
  const custom = JSON.stringify(preferences) !== JSON.stringify(DEFAULT_PREFERENCES);

  // A patch, not a whole object: two changes in the same tick cannot drop each other.
  const update = (patch: Partial<Preferences>) => onChange(patch);

  const setColor = (token: string, value: string | null) => {
    const set = { ...overrides };
    if (value === null || value === PRESETS[preset].tokens[token]) delete set[token];
    else set[token] = value;
    const colors = { ...preferences.colors };
    if (Object.keys(set).length) colors[preset] = set;
    else delete colors[preset];
    update({ colors });
  };

  const resetColors = () => {
    const colors = { ...preferences.colors };
    delete colors[preset];
    update({ colors });
  };

  const resetAll = () => update(DEFAULT_PREFERENCES);

  return (
    <Modal className="settings" id="reader-settings" label="Settings" onClose={onClose}>
      <div className="settings-panel">
        <div className="settings-head">
          <h2>Settings</h2>
          <button type="button" className="icon-button" onClick={onClose} aria-label="Close">
            <svg viewBox="0 0 20 20" aria-hidden="true">
              <path d="M5.5 5.5l9 9M14.5 5.5l-9 9" />
            </svg>
          </button>
        </div>
        <div className="settings-body">
          <section className="settings-field" ref={first}>
            <h3>Theme</h3>
            <Segmented
              className="theme-options"
              label="Theme"
              options={THEME_OPTIONS}
              value={preferences.theme}
              onChange={(theme) => update({ theme })}
            />
          </section>
          <section className="settings-field">
            <h3>
              <label htmlFor="settings-font">Reading font</label>
            </h3>
            <select
              id="settings-font"
              className="settings-select"
              value={preferences.font}
              onChange={(event) => update({ font: event.currentTarget.value as Font })}
            >
              {FONT_OPTIONS.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
            </select>
          </section>
          <section className="settings-field">
            <h3>Text size</h3>
            <Segmented
              className="scale-options"
              label="Text size"
              options={SIZE_OPTIONS}
              value={preferences.textSize}
              onChange={(textSize) => update({ textSize })}
            />
          </section>
          <section className="settings-field">
            <h3>Line spacing</h3>
            <Segmented
              className="spacing-options"
              label="Line spacing"
              options={SPACING_OPTIONS}
              value={preferences.lineSpacing}
              onChange={(lineSpacing) => update({ lineSpacing })}
            />
          </section>
          <section className="settings-field">
            <h3>Note</h3>
            <label className="settings-toggle">
              <span>Show backlinks</span>
              <input
                type="checkbox"
                checked={preferences.showBacklinks}
                onChange={(event) => update({ showBacklinks: event.currentTarget.checked })}
              />
            </label>
            <label className="settings-toggle">
              <span>Show statistics</span>
              <input
                type="checkbox"
                checked={preferences.showStatistics}
                onChange={(event) => update({ showStatistics: event.currentTarget.checked })}
              />
            </label>
          </section>
          <details className="colors">
            <summary>
              <span>Colors</span>
              <span className="colors-for">
                {PRESET_NAMES[preset]}
                {edited > 0 && `, ${edited} changed`}
              </span>
            </summary>
            <p className="colors-note">
              Changes apply to the {PRESET_NAMES[preset]} theme only{preferences.theme === 'system' ? ', the one System uses now' : ''}.
            </p>
            {GROUPS.map((group) => (
              <fieldset key={group} className="color-group">
                <legend>{group}</legend>
                {ROLES.filter((role) => role.group === group).map((role) => {
                  const value = roleColor(preferences, preset, role.token);
                  const changed = role.token in overrides;
                  const { ratio, minimum } = roleContrast(preferences, preset, role.token);
                  const low = ratio < minimum;
                  const inputId = `color${role.token}`;
                  return (
                    <div key={role.token} className="color-row">
                      <label htmlFor={inputId}>{role.label}</label>
                      <span className="color-value">
                        <input
                          id={inputId}
                          type="color"
                          value={value}
                          aria-describedby={low ? `${inputId}-low` : undefined}
                          onChange={(event) => setColor(role.token, event.currentTarget.value.toLowerCase())}
                        />
                        <code>{value}</code>
                      </span>
                      {low && (
                        <span className="contrast-low" id={`${inputId}-low`}>
                          Low contrast {ratio.toFixed(1)}:1
                        </span>
                      )}
                      {changed && (
                        <button
                          type="button"
                          className="color-reset"
                          onClick={() => {
                            setColor(role.token, null);
                            // The button goes away with the override; keep focus on the role.
                            document.getElementById(inputId)?.focus();
                          }}
                          aria-label={`Reset ${role.label}`}
                        >
                          Reset
                        </button>
                      )}
                    </div>
                  );
                })}
              </fieldset>
            ))}
            <button type="button" className="button colors-reset" onClick={resetColors} disabled={edited === 0}>
              Reset all {PRESET_NAMES[preset]} colors
            </button>
          </details>
        </div>
        <div className="settings-foot">
          <button type="button" className="button settings-reset" onClick={resetAll} disabled={!custom}>
            Reset settings
          </button>
        </div>
      </div>
    </Modal>
  );
}
