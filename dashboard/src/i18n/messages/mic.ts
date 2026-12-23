import { defineMessages } from '..';

export const micMsg = defineMessages({
  en: {
    permissionDenied: 'Microphone access denied. Allow it in System Settings → Privacy → Microphone.',
    noMic: 'No microphone found.',
    unsupported: 'This browser cannot record audio here.',
    recordingFailed: 'Recording failed midway; the audio was discarded. Try again.',
    cancelRecording: 'Cancel recording',
    stopAndTranscribe: 'Stop and transcribe',
    transcribingLabel: 'Transcribing audio',
    record: 'Record audio',
    transcribingTitle: 'Transcribing on this Mac (local Whisper)…',
    speakInstead: 'Speak instead of typing',
  },
  pt: {
    permissionDenied: 'Sem permissão para usar o microfone. Libere em Ajustes do Sistema → Privacidade → Microfone.',
    noMic: 'Nenhum microfone encontrado.',
    unsupported: 'Este navegador não permite gravar áudio aqui.',
    recordingFailed: 'A gravação falhou no meio; o áudio foi descartado. Tente de novo.',
    cancelRecording: 'Cancelar gravação',
    stopAndTranscribe: 'Parar e transcrever',
    transcribingLabel: 'Transcrevendo áudio',
    record: 'Gravar áudio',
    transcribingTitle: 'Transcrevendo no Mac (Whisper local)…',
    speakInstead: 'Falar em vez de digitar',
  },
});
