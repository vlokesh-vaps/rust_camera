import type { ConnectionStatus } from '../types';

interface Props {
  status: ConnectionStatus;
  showLabel?: boolean;
  size?: 'sm' | 'md';
}

const statusConfig: Record<ConnectionStatus, { dot: string; label: string; badge: string }> = {
  connected: {
    dot: 'bg-status-online',
    label: 'Online',
    badge: 'badge-online',
  },
  disconnected: {
    dot: 'bg-surface-400',
    label: 'Offline',
    badge: 'badge-offline',
  },
  connecting: {
    dot: 'bg-status-connecting animate-pulse',
    label: 'Connecting',
    badge: 'badge-connecting',
  },
  reconnecting: {
    dot: 'bg-status-warning animate-pulse',
    label: 'Reconnecting',
    badge: 'badge-connecting',
  },
  failed: {
    dot: 'bg-status-error',
    label: 'Error',
    badge: 'badge-error',
  },
  disabled: {
    dot: 'bg-surface-300',
    label: 'Disabled',
    badge: 'badge-disabled',
  },
};

export default function StatusBadge({ status, showLabel = true, size = 'md' }: Props) {
  const cfg = statusConfig[status] ?? statusConfig.disconnected;
  
  return (
    <span className={`badge ${cfg.badge}`}>
      <span className={`w-1.5 h-1.5 rounded-full ${cfg.dot} ${size === 'sm' ? 'w-1 h-1' : ''}`} />
      {showLabel && cfg.label}
    </span>
  );
}
