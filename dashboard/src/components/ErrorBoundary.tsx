import { Component, type ErrorInfo, type ReactNode } from 'react';
import { RefreshIcon, WarningIcon } from './icons/OnebotIcons';

interface ErrorBoundaryProps {
  children: ReactNode;
  fallbackTitle?: string;
  onReset?: () => void;
  resetKey?: string | number | null;
}

interface ErrorBoundaryState {
  error: Error | null;
}

export class ErrorBoundary extends Component<ErrorBoundaryProps, ErrorBoundaryState> {
  state: ErrorBoundaryState = { error: null };

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error('[theONEBOT] UI render error caught by ErrorBoundary:', error, info.componentStack);
  }

  componentDidUpdate(prevProps: ErrorBoundaryProps) {
    if (this.state.error && prevProps.resetKey !== this.props.resetKey) {
      this.setState({ error: null });
    }
  }

  private handleRecover = () => {
    this.setState({ error: null });
    this.props.onReset?.();
  };

  render() {
    if (!this.state.error) {
      return this.props.children;
    }

    const msg = this.state.error.message || 'Erro inesperado ao renderizar esta tela.';
    return (
      <div className="flex h-full min-h-[240px] w-full items-center justify-center p-5">
        <div className="neu-panel w-full max-w-md space-y-3 rounded-[var(--lb-radius-card)] border border-rose-400/35 p-5">
          <div className="flex items-center gap-2.5 text-rose-300">
            <WarningIcon className="h-[18px] w-[18px] shrink-0" />
            <h2 className="text-sm font-semibold lb-text">
              {this.props.fallbackTitle ?? 'Algo saiu do esperado nesta tela'}
            </h2>
          </div>
          <p className="neu-well max-h-28 overflow-auto rounded-[var(--lb-radius-btn)] p-2.5 text-2xs lb-text-muted">
            {msg}
          </p>
          <div className="flex flex-wrap items-center gap-2 pt-1">
            <button
              type="button"
              onClick={this.handleRecover}
              className="neu-btn-gold inline-flex items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-3.5 py-2 text-xs font-semibold"
            >
              <RefreshIcon className="h-4 w-4" />
              <span>Tentar novamente</span>
            </button>
            <button
              type="button"
              onClick={() => window.location.reload()}
              className="neu-btn inline-flex items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-3 py-2 text-xs lb-text-muted"
            >
              Recarregar página
            </button>
          </div>
        </div>
      </div>
    );
  }
}
