import { defineMessages } from '..';

/** Why a requested briefing did not come out. */
export const pulseMsg = defineMessages({
  en: {
    noSignals: 'The signals script returned nothing new, so there is no briefing to write.',
    scriptFailed: 'The signals script failed. Details are in the daemon log.',
    blocked: 'The signals contain secrets, so nothing was sent. Remove them from the script output.',
    noModel: 'No model is available right now. Check the limits and try again later.',
    alreadyRunning: 'A briefing is already being prepared.',
    pulseFailed: 'Could not prepare the briefing. Try again in a moment.',
  },
  pt: {
    noSignals: 'O script de sinais não trouxe novidades, então não há briefing para escrever.',
    scriptFailed: 'O script de sinais falhou. Os detalhes estão no log do daemon.',
    blocked: 'Os sinais contêm segredos, então nada foi enviado. Tire-os da saída do script.',
    noModel: 'Nenhum modelo disponível agora. Confira os limites e tente mais tarde.',
    alreadyRunning: 'Um briefing já está sendo preparado.',
    pulseFailed: 'Não foi possível preparar o briefing. Tente de novo daqui a pouco.',
  },
});

export type PulseProblem = keyof typeof pulseMsg.en;

export function pulseProblemOf(status: string): PulseProblem | null {
  switch (status) {
    case 'ok':
    case 'skipped_no_delta':
    case 'skipped_already_ran':
      return null;
    case 'no_signals':
      return 'noSignals';
    case 'harvester_error':
      return 'scriptFailed';
    case 'dlp_blocked':
      return 'blocked';
    case 'slots_unavailable':
      return 'noModel';
    case 'already_running':
      return 'alreadyRunning';
    default:
      return 'pulseFailed';
  }
}
