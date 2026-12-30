/// <reference types="vite/client" />
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import { ErrorBoundary } from './components/ErrorBoundary';
import './index.css';

if ('serviceWorker' in navigator && window.location.protocol !== 'file:') {
  window.addEventListener('load', () => {
    navigator.serviceWorker.register('/sw.js').catch(() => {});
  });
}

const root = createRoot(document.getElementById('root')!);

// Dev-only mascot/bots lab; `import.meta.env.DEV` is false in builds, so it is dropped.
if (import.meta.env.DEV && window.location.pathname === '/__lab') {
  void import('./dev/MascotLab').then(({ MascotLab }) =>
    root.render(
      <StrictMode>
        <ErrorBoundary>
          <MascotLab />
        </ErrorBoundary>
      </StrictMode>,
    ),
  );
} else {
  root.render(
    <StrictMode>
      <ErrorBoundary>
        <App />
      </ErrorBoundary>
    </StrictMode>,
  );
}
