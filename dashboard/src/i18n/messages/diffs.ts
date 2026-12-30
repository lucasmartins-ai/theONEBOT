import { defineMessages } from '..';

export const diffsMsg = defineMessages({
  en: {
    worktrees: 'Branches with changes',
    noWorktrees: 'No branch has changes right now. Coding tasks from Projects show up here.',
    unifiedDiff: 'Changes',
    filesCount: ({ n }) => (n === 1 ? '1 file' : `${n} files`),
    noChanges: 'This task has no pending changes.',
    filesCountTruncated: '{n} files, cut short',
  },
  pt: {
    worktrees: 'Branches com mudanças',
    noWorktrees: 'Nenhum branch com mudanças agora. As tarefas de código de Projetos aparecem aqui.',
    unifiedDiff: 'Mudanças',
    filesCount: ({ n }) => (n === 1 ? '1 arquivo' : `${n} arquivos`),
    noChanges: 'Esta tarefa não tem mudanças pendentes.',
    filesCountTruncated: '{n} arquivos, exibição cortada',
  },
});
