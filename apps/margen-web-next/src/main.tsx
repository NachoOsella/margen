import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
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

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
