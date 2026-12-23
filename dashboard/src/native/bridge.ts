import type { ColorMode, SurfaceEngine } from '../theme/types';

export interface NativeBootstrap {
  platform: 'macos';
  version: string;
  token?: string;
}

interface WebKitMessageHandler {
  postMessage: (message: Record<string, unknown>) => void;
}

declare global {
  interface Window {
    __THEONEBOT_NATIVE__?: NativeBootstrap;
    webkit?: {
      messageHandlers?: {
        theonebot?: WebKitMessageHandler;
      };
    };
  }
}

export function getNativeBootstrap(): NativeBootstrap | null {
  if (typeof window === 'undefined') return null;
  const b = window.__THEONEBOT_NATIVE__;
  if (b && b.platform === 'macos') {
    return b;
  }
  return null;
}

export function isMacNative(): boolean {
  return getNativeBootstrap() !== null;
}

function postNative(type: string, payload: Record<string, unknown>): void {
  try {
    window.webkit?.messageHandlers?.theonebot?.postMessage({ type, ...payload });
  } catch {
    // Running outside WKWebView; silently ignore.
  }
}

export function postThemeChanged(params: {
  surface: SurfaceEngine;
  colorMode: ColorMode;
  resolvedMode: 'dark' | 'light';
  translucency: number;
  bgHex: string;
}): void {
  postNative('themeChanged', params);
}

export function postStatusUpdate(params: {
  approvalsCount: number;
  healthySlots: number;
  totalSlots: number;
  sseConnected: boolean;
}): void {
  postNative('statusUpdate', params);
}

export function postNativeNotification(params: {
  id: string;
  title: string;
  body: string;
}): void {
  postNative('notify', params);
}

export function requestDaemonRestart(): void {
  postNative('daemonRestart', {});
}
