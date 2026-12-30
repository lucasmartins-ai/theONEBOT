import type { ReactNode, SVGProps } from 'react';

/**
 * The theONEBOT icon set.
 *
 * One grid (20 x 20), one line (1.5, round caps and joins), one colour (`currentColor`).
 * Shapes are built from the ring of the brand mark: closed bodies keep a small opening,
 * nodes are rings, and nothing is filled except a dot that carries meaning.
 */
export interface OnebotIconProps extends Omit<SVGProps<SVGSVGElement>, 'ref'> {
  size?: number | string;
  title?: string;
}

export type OnebotIcon = (props: OnebotIconProps) => ReactNode;

function icon(name: string, art: ReactNode): OnebotIcon {
  function Icon({ size = 20, title, className, ...rest }: OnebotIconProps) {
    const labelled = Boolean(title || rest['aria-label'] || rest['aria-labelledby']);
    return (
      <svg
        xmlns="http://www.w3.org/2000/svg"
        width={size}
        height={size}
        viewBox="0 0 20 20"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
        strokeLinejoin="round"
        role={labelled ? 'img' : undefined}
        aria-hidden={labelled ? undefined : true}
        focusable="false"
        {...rest}
        className={className ? `lb-icon ${className}` : 'lb-icon'}
      >
        {title ? <title>{title}</title> : null}
        {art}
      </svg>
    );
  }
  Icon.displayName = `${name}Icon`;
  return Icon;
}

/** A small filled dot: the only solid shape in the set. */
const dot = (cx: number, cy: number, r = 1) => (
  <circle cx={cx} cy={cy} r={r} fill="currentColor" stroke="none" />
);

/* ── Places ─────────────────────────────────────────────────────────────── */

/** One ring leads, two follow. */
export const SwarmsIcon = icon(
  'Swarms',
  <>
    <circle cx="10" cy="4.75" r="2.25" />
    <circle cx="4.75" cy="15" r="2.25" />
    <circle cx="15.25" cy="15" r="2.25" />
    <path d="M10 7v3M10 10H6.75a2 2 0 0 0-2 2v.75M10 10h3.25a2 2 0 0 1 2 2v.75" />
  </>,
);

export const ProjectsIcon = icon(
  'Projects',
  <path d="M7.5 16H4.75A1.75 1.75 0 0 1 3 14.25V5.75C3 4.8 3.8 4 4.75 4h2.6c.5 0 .97.2 1.3.57L9.9 6h5.35C16.2 6 17 6.8 17 7.75v6.5c0 .95-.8 1.75-1.75 1.75H11" />,
);

export const ProjectAddIcon = icon(
  'ProjectAdd',
  <path d="M9.5 16H4.75A1.75 1.75 0 0 1 3 14.25V5.75C3 4.8 3.8 4 4.75 4h2.6c.5 0 .97.2 1.3.57L9.9 6h5.35C16.2 6 17 6.8 17 7.75V9M15 12v5M12.5 14.5h5" />,
);

export const ProjectSyncIcon = icon(
  'ProjectSync',
  <path d="M8 16H4.75A1.75 1.75 0 0 1 3 14.25V5.75C3 4.8 3.8 4 4.75 4h2.6c.5 0 .97.2 1.3.57L9.9 6h5.35C16.2 6 17 6.8 17 7.75v1M11.2 13.2a3.1 3.1 0 0 1 5.6-.7v-1.7M16.9 15.3a3.1 3.1 0 0 1-5.6.7v1.7" />,
);

export const ChatIcon = icon(
  'Chat',
  <path d="M10.5 15.5H14a3 3 0 0 0 3-3V7a3 3 0 0 0-3-3H6a3 3 0 0 0-3 3v10l3.4-1.5h.85" />,
);

export const ChatAddIcon = icon(
  'ChatAdd',
  <path d="M10.5 15.5H14a3 3 0 0 0 3-3V7a3 3 0 0 0-3-3H6a3 3 0 0 0-3 3v10l3.4-1.5h.85M10 7.25v5M7.5 9.75h5" />,
);

export const ChatsIcon = icon(
  'Chats',
  <path d="M7 12.5 4 14V6.25C4 5 5 4 6.25 4h5.5C13 4 14 5 14 6.25v4c0 1.25-1 2.25-2.25 2.25H7M16.5 8v9L14 15.5H9.5" />,
);

export const ComposeIcon = icon(
  'Compose',
  <path d="M9 4H5.75A1.75 1.75 0 0 0 4 5.75v8.5c0 .95.8 1.75 1.75 1.75h8.5c.95 0 1.75-.8 1.75-1.75V11M8 12l.55-2.3 6.3-6.3a1.24 1.24 0 0 1 1.75 1.75l-6.3 6.3L8 12Z" />,
);

/** A stream of posts, each opened by its author. */
export const BoardIcon = icon(
  'Board',
  <>
    <circle cx="4.75" cy="5.5" r="1.5" />
    <circle cx="4.75" cy="14.5" r="1.5" />
    <path d="M9 5.5h8M9 10h5M9 14.5h8" />
  </>,
);

export const MembersIcon = icon(
  'Members',
  <>
    <circle cx="7.5" cy="6.75" r="2.75" />
    <path d="M2.5 16c.5-2.6 2.5-4 5-4s4.5 1.4 5 4M13.25 4.3a2.75 2.75 0 0 1 0 4.9M15 12.3c1.4.6 2.3 1.9 2.6 3.7" />
  </>,
);

export const UserIcon = icon(
  'User',
  <>
    <circle cx="10" cy="6.75" r="3" />
    <path d="M4 16.5c.6-2.9 3-4.5 6-4.5s5.4 1.6 6 4.5" />
  </>,
);

export const UserPlusIcon = icon(
  'UserPlus',
  <>
    <circle cx="8" cy="6.75" r="2.75" />
    <path d="M2.75 16c.5-2.6 2.6-4 5.25-4 1.2 0 2.3.3 3.2.85M15 11.5v5M12.5 14h5" />
  </>,
);

export const UserOffIcon = icon(
  'UserOff',
  <>
    <circle cx="8" cy="6.75" r="2.75" />
    <path d="M2.75 16c.5-2.6 2.6-4 5.25-4 1.2 0 2.3.3 3.2.85M13.25 12.25l3.5 3.5M16.75 12.25l-3.5 3.5" />
  </>,
);

export const GraphIcon = icon(
  'Graph',
  <>
    <rect x="3" y="3" width="5" height="5" rx="1.25" />
    <rect x="12" y="12" width="5" height="5" rx="1.25" />
    <path d="M8 5.5h4.5a2 2 0 0 1 2 2V12M5.5 8v4.5a2 2 0 0 0 2 2H12" />
  </>,
);

export const NetworkIcon = icon(
  'Network',
  <>
    <circle cx="10" cy="10" r="2" />
    <circle cx="4" cy="4.5" r="1.25" />
    <circle cx="16" cy="4.5" r="1.25" />
    <circle cx="10" cy="17" r="1.25" />
    <path d="m5 5.4 3.5 3.2M15 5.4l-3.5 3.2M10 12v3.75" />
  </>,
);

/* ── Code ───────────────────────────────────────────────────────────────── */

export const WorktreeIcon = icon(
  'Worktree',
  <>
    <circle cx="5.5" cy="4.75" r="1.75" />
    <circle cx="5.5" cy="15.25" r="1.75" />
    <circle cx="14.5" cy="6.75" r="1.75" />
    <path d="M5.5 6.5v7M14.5 8.5v.25a2.75 2.75 0 0 1-2.75 2.75H8.25A2.75 2.75 0 0 0 5.6 13.5" />
  </>,
);

export const MergeIcon = icon(
  'Merge',
  <>
    <circle cx="5.5" cy="4.75" r="1.75" />
    <circle cx="5.5" cy="15.25" r="1.75" />
    <circle cx="14.5" cy="13.25" r="1.75" />
    <path d="M5.5 6.5v7M5.6 7a6.25 6.25 0 0 0 6.25 6.25h.9" />
  </>,
);

export const PullRequestIcon = icon(
  'PullRequest',
  <>
    <circle cx="5.5" cy="4.75" r="1.75" />
    <circle cx="5.5" cy="15.25" r="1.75" />
    <circle cx="14.5" cy="15.25" r="1.75" />
    <path d="M5.5 6.5v7M14.5 13.5V7.75a2 2 0 0 0-2-2H10M11.75 4 10 5.75l1.75 1.75" />
  </>,
);

/** What came in, what went out, and the line between them. */
export const DiffIcon = icon(
  'Diff',
  <path d="M10 3v14M3 7.5h4M5 5.5v4M13 12.5h4" />,
);

export const FileCodeIcon = icon(
  'FileCode',
  <path d="M12 3H6.25C5.3 3 4.5 3.8 4.5 4.75v10.5c0 .95.8 1.75 1.75 1.75h7.5c.95 0 1.75-.8 1.75-1.75V6.5L12 3ZM8.75 9 7 10.9l1.75 1.85M11.25 9 13 10.9l-1.75 1.85" />,
);

export const FileTextIcon = icon(
  'FileText',
  <path d="M12 3H6.25C5.3 3 4.5 3.8 4.5 4.75v10.5c0 .95.8 1.75 1.75 1.75h7.5c.95 0 1.75-.8 1.75-1.75V6.5L12 3ZM7.5 9.5h5M7.5 12.75h3" />,
);

export const TerminalIcon = icon('Terminal', <path d="m4 5.5 4.5 4.5L4 14.5M10.5 14.75H16" />);

export const CodeIcon = icon(
  'Code',
  <path d="M6.5 6 3 10l3.5 4M13.5 6l3.5 4-3.5 4M11.25 4.5l-2.5 11" />,
);

export const ToolIcon = icon(
  'Tool',
  <path d="M12.6 3.4a4 4 0 0 0-3.4 5.4l-5.1 5.1a1.4 1.4 0 0 0 2 2l5.1-5.1a4 4 0 0 0 5.2-4.4l-2.2 2-2.3-.6-.6-2.3 1.3-2.1Z" />,
);

export const CommandIcon = icon(
  'Command',
  <path d="M8 8h4v4H8zM8 8V5.75A2.25 2.25 0 1 0 5.75 8H8ZM12 8h2.25A2.25 2.25 0 1 0 12 5.75V8ZM12 12v2.25A2.25 2.25 0 1 0 14.25 12H12ZM8 12H5.75A2.25 2.25 0 1 0 8 14.25V12Z" />,
);

/* ── State ──────────────────────────────────────────────────────────────── */

export const CheckIcon = icon('Check', <path d="m4.5 10.5 3.75 3.75L15.5 6" />);

export const CheckRingIcon = icon(
  'CheckRing',
  <path d="M16.6 8.2A7 7 0 1 1 12.9 3.6M7.25 9.75 10 12.5l6.5-7" />,
);

export const TasksIcon = icon(
  'Tasks',
  <path d="m3.25 5.5 1.25 1.25L7 4.25M3.25 13.5l1.25 1.25L7 12.25M10.5 5.75H17M10.5 13.75H17" />,
);

export const WarningIcon = icon(
  'Warning',
  <>
    <path d="M12.7 16H4.4a1.5 1.5 0 0 1-1.3-2.25l5.6-9.7a1.5 1.5 0 0 1 2.6 0l5.6 9.7A1.5 1.5 0 0 1 15.6 16M10 8v3.25" />
    {dot(10, 13.6, 0.9)}
  </>,
);

export const ShieldIcon = icon(
  'Shield',
  <path d="M12.6 15.9c-.8.5-1.6.9-2.6 1.3-3.7-1.4-6-4-6-7.7V5l6-2.2L16 5v4.5c0 1.5-.4 2.9-1.1 4" />,
);

export const ApprovalsIcon = icon(
  'Approvals',
  <path d="M12.6 15.9c-.8.5-1.6.9-2.6 1.3-3.7-1.4-6-4-6-7.7V5l6-2.2L16 5v4.5c0 1.5-.4 2.9-1.1 4M7.25 9.75l2 2L13 8" />,
);

export const ShieldAlertIcon = icon(
  'ShieldAlert',
  <>
    <path d="M12.6 15.9c-.8.5-1.6.9-2.6 1.3-3.7-1.4-6-4-6-7.7V5l6-2.2L16 5v4.5c0 1.5-.4 2.9-1.1 4M10 6.75V10" />
    {dot(10, 12.4, 0.9)}
  </>,
);

export const HealthIcon = icon(
  'Health',
  <path d="M10 16.25c-4-2.6-6.75-5.1-6.75-8.4A3.6 3.6 0 0 1 6.85 4.2c1.3 0 2.5.7 3.15 1.8a3.65 3.65 0 0 1 3.15-1.8 3.6 3.6 0 0 1 3.6 3.65c0 .5-.06 1-.18 1.4M8 11h2l1.5-2.5L13.25 13l1-2H17" />,
);

export const ActivityIcon = icon('Activity', <path d="M3 10.5h3L8.25 4.5l4 11 2.25-5H17" />);

export const ClockIcon = icon(
  'Clock',
  <path d="M16.6 8.2A7 7 0 1 1 13.5 3.95M10 6v4.25l2.75 1.75" />,
);

export const CloseRingIcon = icon(
  'CloseRing',
  <path d="M16.6 8.2A7 7 0 1 1 13.5 3.95M7.75 7.75l4.5 4.5M12.25 7.75l-4.5 4.5" />,
);

export const GaugeIcon = icon(
  'Gauge',
  <>
    <path d="M4.6 15a7.25 7.25 0 1 1 10.8 0M10.7 10.8l3-3.3" />
    <circle cx="10" cy="11.5" r="1" />
  </>,
);

export const LoaderIcon = icon('Loader', <path d="M10 3a7 7 0 1 1-6.6 4.7" />);

export const LiveIcon = icon(
  'Live',
  <>
    {dot(10, 10, 1.6)}
    <path d="M6.6 13.4a4.8 4.8 0 0 1 0-6.8M13.4 6.6a4.8 4.8 0 0 1 0 6.8M4.3 15.7a8 8 0 0 1 0-11.4M15.7 4.3a8 8 0 0 1 0 11.4" />
  </>,
);

/* ── Actions ────────────────────────────────────────────────────────────── */

export const PlusIcon = icon('Plus', <path d="M10 4v12M4 10h12" />);
export const CloseIcon = icon('Close', <path d="m5 5 10 10M15 5 5 15" />);
export const SendIcon = icon('Send', <path d="M10 16V4.5M5 9.25l5-5 5 5" />);
export const MicIcon = icon(
  'Mic',
  <>
    <rect x="7.5" y="2.75" width="5" height="8.5" rx="2.5" />
    <path d="M4.5 9.5a5.5 5.5 0 0 0 11 0M10 15v2.25" />
  </>,
);
export const PlayIcon = icon(
  'Play',
  <path d="M6.5 4.9v10.2c0 .7.8 1.1 1.4.75l8-5.1a.9.9 0 0 0 0-1.5l-8-5.1a.9.9 0 0 0-1.4.75Z" />,
);
export const PauseIcon = icon('Pause', <path d="M7 4.5v11M13 4.5v11" />);
export const StopIcon = icon('Stop', <rect x="5" y="5" width="10" height="10" rx="2" />);
export const RefreshIcon = icon(
  'Refresh',
  <path d="M4 8.25a6.25 6.25 0 0 1 11-1.9L16.25 8M16.5 4v4h-4M16 11.75a6.25 6.25 0 0 1-11 1.9L3.75 12M3.5 16v-4h4" />,
);
export const RetryIcon = icon(
  'Retry',
  <path d="M4.25 7.5a6.5 6.5 0 1 1-.7 3.5M3.75 3.75V7.5H7.5" />,
);
export const UndoIcon = icon(
  'Undo',
  <path d="M7 4 3.5 7.5 7 11M3.75 7.5h8a4.25 4.25 0 0 1 0 8.5H8" />,
);
export const SearchIcon = icon(
  'Search',
  <path d="M12.9 12.9 17 17M14.5 9A5.5 5.5 0 1 1 9 3.5c2.2 0 4 1.2 4.9 3" />,
);
export const FilterIcon = icon('Filter', <path d="M3 5.5h14M5.75 10h8.5M8.5 14.5h3" />);
export const SettingsIcon = icon(
  'Settings',
  <>
    <circle cx="7.25" cy="6" r="1.9" />
    <circle cx="12.75" cy="14" r="1.9" />
    <path d="M3 6h2.35M9.15 6H17M3 14h7.85M14.65 14H17" />
  </>,
);
export const CopyIcon = icon(
  'Copy',
  <path d="M7.5 5.25C7.5 4 8.3 3.5 9.25 3.5h5.5c.95 0 1.75.8 1.75 1.75v5.5c0 .95-.8 1.75-1.75 1.75H9.25A1.75 1.75 0 0 1 7.5 10.75V8M4.75 7.75c-.75.2-1.25.9-1.25 1.7v5.3c0 .95.8 1.75 1.75 1.75h5.3c.8 0 1.5-.5 1.7-1.25" />,
);
export const EditIcon = icon(
  'Edit',
  <path d="M11.5 5.5 4.6 12.4 3.75 16.25l3.85-.85L14.5 8.5M11.5 5.5l1.4-1.4a2.1 2.1 0 0 1 3 3L14.5 8.5M11.5 5.5l3 3" />,
);
export const TrashIcon = icon(
  'Trash',
  <path d="M3.5 5.75h13M7.75 5.5V4.25c0-.7.55-1.25 1.25-1.25h2c.7 0 1.25.55 1.25 1.25V5.5M5.25 5.75l.6 9.6c.05.95.8 1.65 1.75 1.65h4.8c.95 0 1.7-.7 1.75-1.65l.35-5.6" />,
);
export const ArchiveIcon = icon(
  'Archive',
  <path d="M3 4h14v3.5H3zM4.25 7.5v6.75c0 .95.8 1.75 1.75 1.75h8c.95 0 1.75-.8 1.75-1.75V7.5M8.25 10.75h3.5" />,
);
export const RestoreIcon = icon(
  'Restore',
  <path d="M3 4h14v3.5H3zM4.25 7.5v6.75c0 .95.8 1.75 1.75 1.75H7M13 16h1c.95 0 1.75-.8 1.75-1.75V7.5M10 17v-6M7.75 13 10 10.75 12.25 13" />,
);
export const PinIcon = icon(
  'Pin',
  <path d="M7 3.5h6M8 3.5v4.75L5.5 11v1.25h9V11L12 8.25V3.5M10 12.25V17" />,
);
export const LinkIcon = icon(
  'Link',
  <path d="M8.5 11.5a3 3 0 0 0 4.25 0l2.9-2.9a3 3 0 0 0-4.25-4.25l-.9.9M11.5 8.5a3 3 0 0 0-4.25 0l-2.9 2.9a3 3 0 0 0 4.25 4.25l.9-.9" />,
);
export const ExternalIcon = icon(
  'External',
  <path d="M8.5 4.5H5.75C4.8 4.5 4 5.3 4 6.25v8c0 .95.8 1.75 1.75 1.75h8c.95 0 1.75-.8 1.75-1.75V11.5M11.5 3.75h4.75V8.5M16 4l-6.5 6.5" />,
);
export const DownloadIcon = icon(
  'Download',
  <path d="M10 3.5v8.75M6 8.5l4 4 4-4M4 16.25h12" />,
);
export const UploadIcon = icon('Upload', <path d="M10 12.5V3.75M6 7.5l4-4 4 4M4 16.25h12" />);
export const LogOutIcon = icon(
  'LogOut',
  <path d="M11.5 4H5.75C4.8 4 4 4.8 4 5.75v8.5c0 .95.8 1.75 1.75 1.75h5.75M8.5 10H17M13.75 6.75 17 10l-3.25 3.25" />,
);
export const EyeIcon = icon(
  'Eye',
  <>
    <path d="M16 12.4c.6-.7 1.1-1.5 1.5-2.4C16 6.7 13.2 5 10 5S4 6.7 2.5 10c1.5 3.3 4.3 5 7.5 5 1.1 0 2.2-.2 3.2-.6" />
    <circle cx="10" cy="10" r="2.25" />
  </>,
);
export const RuleAddIcon = icon(
  'RuleAdd',
  <path d="M9 16H6.25A1.75 1.75 0 0 1 4.5 14.25V4.75C4.5 3.8 5.3 3 6.25 3h7.5c.95 0 1.75.8 1.75 1.75V9M7.75 6.5h4.5M14.5 12v5M12 14.5h5" />,
);
export const NoteWarningIcon = icon(
  'NoteWarning',
  <>
    <path d="M10.5 15.5H14a3 3 0 0 0 3-3V7a3 3 0 0 0-3-3H6a3 3 0 0 0-3 3v10l3.4-1.5h.85M10 7v3" />
    {dot(10, 12.3, 0.9)}
  </>,
);
export const FitIcon = icon(
  'Fit',
  <path d="M3.5 7.5V5.25c0-.95.8-1.75 1.75-1.75H7.5M12.5 3.5h2.25c.95 0 1.75.8 1.75 1.75V7.5M16.5 12.5v2.25c0 .95-.8 1.75-1.75 1.75H12.5M7.5 16.5H5.25a1.75 1.75 0 0 1-1.75-1.75V12.5" />,
);
export const CompactIcon = icon(
  'Compact',
  <path d="M16.5 8H12V3.5M3.5 12H8v4.5M12 8l4.5-4.5M8 12l-4.5 4.5" />,
);
export const ZoomIcon = icon(
  'Zoom',
  <path d="M12.9 12.9 17 17M14.5 9A5.5 5.5 0 1 1 9 3.5c2.2 0 4 1.2 4.9 3M9 6.75v4.5M6.75 9h4.5" />,
);

/* ── Direction and frame ────────────────────────────────────────────────── */

export const BackIcon = icon('Back', <path d="M16 10H4.5M9.25 5l-5 5 5 5" />);
export const ArrowDownIcon = icon('ArrowDown', <path d="M10 4v11.5M5 10.75l5 5 5-5" />);
export const ArrowUpRightIcon = icon('ArrowUpRight', <path d="M6 14 14 6M7.25 5.75H14.25V12.75" />);
export const ArrowUpLeftIcon = icon('ArrowUpLeft', <path d="M14 14 6 6M5.75 12.75V5.75H12.75" />);
export const ChevronDownIcon = icon('ChevronDown', <path d="m5.5 8 4.5 4.5L14.5 8" />);
export const ChevronUpIcon = icon('ChevronUp', <path d="m5.5 12 4.5-4.5 4.5 4.5" />);
export const ChevronRightIcon = icon('ChevronRight', <path d="m8 5.5 4.5 4.5L8 14.5" />);
export const ChevronLeftIcon = icon('ChevronLeft', <path d="M12 5.5 7.5 10l4.5 4.5" />);
export const MenuIcon = icon('Menu', <path d="M3.5 6.5h13M3.5 13.5h8.5" />);
export const MoreIcon = icon(
  'More',
  <>
    {dot(4.75, 10, 1.25)}
    {dot(10, 10, 1.25)}
    {dot(15.25, 10, 1.25)}
  </>,
);
export const SidebarIcon = icon(
  'Sidebar',
  <>
    <rect x="3" y="4" width="14" height="12" rx="2.25" />
    <path d="M7.75 4v12" />
  </>,
);
/** The right panel, with what is running in it. */
export const OperationsIcon = icon(
  'Operations',
  <>
    <rect x="3" y="4" width="14" height="12" rx="2.25" />
    <path d="M11.5 4v12M13.9 7.5h.8M13.9 10h.8" />
  </>,
);

/* ── The rest of the house ──────────────────────────────────────────────── */

/** Four places, one of them round: the tools menu. */
export const ToolsIcon = icon(
  'Tools',
  <>
    <rect x="3.5" y="3.5" width="5" height="5" rx="1.25" />
    <rect x="3.5" y="11.5" width="5" height="5" rx="1.25" />
    <rect x="11.5" y="11.5" width="5" height="5" rx="1.25" />
    <circle cx="14" cy="6" r="2.5" />
  </>,
);
export const SunIcon = icon(
  'Sun',
  <>
    <circle cx="10" cy="10" r="3.25" />
    <path d="M10 2.75v1.5M10 15.75v1.5M2.75 10h1.5M15.75 10h1.5M4.9 4.9l1 1M14.1 14.1l1 1M15.1 4.9l-1 1M5.9 14.1l-1 1" />
  </>,
);
export const MoonIcon = icon(
  'Moon',
  <path d="M16.5 11.8A6.75 6.75 0 1 1 8.2 3.5a5.4 5.4 0 0 0 8.3 8.3Z" />,
);
export const AutoModeIcon = icon(
  'AutoMode',
  <>
    <circle cx="10" cy="10" r="6.5" />
    <path d="M10 3.5v13M10 6.5l5 -1M10 10h6.5M10 13.5l5 1" />
  </>,
);
export const LanguageIcon = icon(
  'Language',
  <path d="M3 5.5h8M7 3.5v2M9.5 5.5C9 8.5 6.75 11 3.5 12.25M5 5.5c.6 2.5 2.5 4.5 5 5.5M9.75 16.5l3.5-8 3.5 8M11 13.75h4.5" />,
);
export const FeedIcon = icon(
  'Feed',
  <path d="M15 16H5.25A1.75 1.75 0 0 1 3.5 14.25V4h10v10.5a1.5 1.5 0 0 0 3 0V8M6.5 7h4M6.5 10h4M6.5 13H9" />,
);
export const IdeasIcon = icon(
  'Ideas',
  <path d="M7.75 13.5c0-1.6-2.75-2.5-2.75-5.75a5 5 0 0 1 9.4-2.4M15 7.75c0 3.25-2.75 4.15-2.75 5.75M7.75 13.5h4.5M8.5 16.5h3" />,
);
export const GoalsIcon = icon(
  'Goals',
  <>
    <path d="M16.7 8a7 7 0 1 1-4.7-4.7" />
    <path d="M13.2 9.2A3.3 3.3 0 1 1 10.8 6.8M10 10l6.5-6.5" />
  </>,
);
export const LibraryIcon = icon(
  'Library',
  <path d="M4 4v12M8 4v12M11.3 4.9l1.9-.6 3.3 11.1-1.9.6L11.3 4.9ZM4 16h4M4 4h4" />,
);
export const CompanyIcon = icon(
  'Company',
  <path d="M4 16.5V5.25C4 4.3 4.8 3.5 5.75 3.5h3.5c.95 0 1.75.8 1.75 1.75V16.5M11 8.5h3.25c.95 0 1.75.8 1.75 1.75v6.25M2.75 16.5h14.5M6.5 7h2M6.5 10h2M6.5 13h2" />,
);
export const BotsIcon = icon(
  'Bots',
  <>
    <rect x="3.75" y="6.5" width="12.5" height="9" rx="2.75" />
    <path d="M10 6.5v-3M8 10.25v1.5M12 10.25v1.5" />
  </>,
);
export const PoolIcon = icon(
  'Pool',
  <>
    <rect x="5.5" y="5.5" width="9" height="9" rx="2" />
    <path d="M8 3v2.5M12 3v2.5M8 14.5V17M12 14.5V17M3 8h2.5M3 12h2.5M14.5 8H17M14.5 12H17" />
  </>,
);
export const PaletteIcon = icon(
  'Palette',
  <>
    <path d="M10 3a7 7 0 1 0 0 14c1.2 0 1.75-.8 1.75-1.6 0-1.1-.9-1.5-.9-2.5 0-.8.6-1.4 1.5-1.4h1.9A2.75 2.75 0 0 0 17 8.75C16.5 5.5 13.6 3 10 3Z" />
    {dot(6.75, 9.5, 0.9)}
    {dot(9.25, 6.5, 0.9)}
    {dot(13, 7.5, 0.9)}
  </>,
);
export const PhoneIcon = icon(
  'Phone',
  <path d="M8.5 17H7.25A1.75 1.75 0 0 1 5.5 15.25V4.75C5.5 3.8 6.3 3 7.25 3h5.5c.95 0 1.75.8 1.75 1.75v10.5c0 .95-.8 1.75-1.75 1.75H11.5M9 5.5h2" />,
);
export const MemoryIcon = icon(
  'Memory',
  <path d="M16 5.5C16 6.9 13.3 8 10 8S4 6.9 4 5.5 6.7 3 10 3s6 1.1 6 2.5ZM4 5.5v9C4 15.9 6.7 17 10 17s6-1.1 6-2.5v-9M4 10c0 1.4 2.7 2.5 6 2.5 1.6 0 3-.25 4.1-.7" />,
);
export const LearningIcon = icon(
  'Learning',
  <path d="M10 5.5C8.6 4.3 6.7 3.75 4 3.75A.75.75 0 0 0 3.25 4.5v9.75c0 .4.35.75.75.75 2.7 0 4.6.55 6 1.75M10 5.5c1.4-1.2 3.3-1.75 6-1.75.4 0 .75.35.75.75v9.75c0 .4-.35.75-.75.75-2.7 0-4.6.55-6 1.75M10 5.5v7.5" />,
);
export const SetupIcon = icon(
  'Setup',
  <path d="M10 3v4.5M6.25 5.25a6.25 6.25 0 1 0 7.5 0" />,
);
export const KeyIcon = icon(
  'Key',
  <>
    <circle cx="6.75" cy="13.25" r="3.25" />
    <path d="m9.2 10.8 7.05-7.05M13.5 6.5l2.25 2.25" />
  </>,
);
export const BoltIcon = icon(
  'Bolt',
  <path d="M11 3 4.75 11.25H9.5L8.75 17 15.25 8.5H10.4L11 3Z" />,
);
export const SimpleModeIcon = icon(
  'SimpleMode',
  <>
    <circle cx="10" cy="10" r="6.75" />
    <path d="M7 10h6" />
  </>,
);
