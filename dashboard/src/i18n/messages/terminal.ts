import { defineMessages } from '..';

export const terminalMsg = defineMessages({
  en: {
    ptySession: 'PTY session',
    selectSession: 'Select PTY session...',
    newShell: 'New shell',
    live: 'LIVE',
    offline: 'offline',
    controlOn: 'Control on',
    takeControl: 'Take control',
    emptyHint: 'Click “New shell” to open a remote PTY terminal or pick an active session.',
    sendKey: 'Send {key}',
    takeControlFirst: 'Click Take control first',
  },
  pt: {
    ptySession: 'Sessão PTY',
    selectSession: 'Selecionar sessão PTY...',
    newShell: 'Novo Shell',
    live: 'LIVE',
    offline: 'offline',
    controlOn: 'Controle ativo',
    takeControl: 'Assumir controle',
    emptyHint: 'Clique em “Novo Shell” para abrir um terminal PTY remoto ou escolha uma sessão ativa.',
    sendKey: 'Enviar {key}',
    takeControlFirst: 'Clique em Assumir controle primeiro',
  },
});
