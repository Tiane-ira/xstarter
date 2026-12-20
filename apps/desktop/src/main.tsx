import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './app/App';
import { initTooltipSupport } from './core/tooltip';
import './styles/themes.css';
import './styles/app.css';

void initTooltipSupport();

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
