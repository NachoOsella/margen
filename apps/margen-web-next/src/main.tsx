import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import { VAULT_HREF } from './route';
import './styles.css';

const { hash } = window.location;
if (VAULT_HREF && new URLSearchParams(hash.slice(1)).has('token')) {
  // Existing pairing links still work. Keep the credential in the fragment on the same origin.
  window.location.replace(VAULT_HREF + hash);
} else {
  createRoot(document.getElementById('root')!).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
