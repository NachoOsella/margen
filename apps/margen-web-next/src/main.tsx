import { lazy, StrictMode, Suspense } from 'react';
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

const privateVault = import.meta.env.VITE_GITHUB_VAULT === '1' &&
  new URLSearchParams(window.location.search).get('vault') === 'github';
const GitHubVault = privateVault ? lazy(() => import('./GitHubVault')) : null;
if (privateVault) {
  // Recheck the server session instead of restoring private notes after logout via Back.
  window.addEventListener('pageshow', (event) => {
    if (event.persisted) window.location.reload();
  });
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    {GitHubVault ? <Suspense fallback={<p role="status">Loading vault…</p>}><GitHubVault /></Suspense> : <App />}
  </StrictMode>,
);
