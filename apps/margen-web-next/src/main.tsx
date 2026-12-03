import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import { applyTheme, DARK_QUERY, readPreferences } from './preferences';
import './styles.css';

// Old pairing links may still be opened. Discard the credential without changing note anchors.
function discardPairingFragment() {
  const url = new URL(window.location.href);
  if (!new URLSearchParams(url.hash.slice(1)).has('token')) return;
  url.hash = '';
  window.history.replaceState(window.history.state, '', url);
}
discardPairingFragment();
window.addEventListener('hashchange', discardPairingFragment);

const preferences = readPreferences();
applyTheme(preferences.theme, window.matchMedia(DARK_QUERY).matches);

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App initialPreferences={preferences} />
  </StrictMode>,
);
