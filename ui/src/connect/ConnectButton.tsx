import { memo } from 'react';
import { rpc, useSlice } from '../core';
import './connect.css';

function ConnectIcon({ size = 16 }: { size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.9"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <rect x="2" y="4" width="13" height="10" rx="2" />
      <path d="M6 18h5" />
      <path d="M8.5 14v4" />
      <rect x="15" y="9" width="7" height="12" rx="1.6" />
      <circle cx="18.5" cy="18" r="0.7" fill="currentColor" stroke="none" />
    </svg>
  );
}

export const ConnectButton = memo(function ConnectButton() {
  const open = useSlice('ui.connect', (c) => c?.open ?? false);
  const peerCount = useSlice('ui.connect', (c) => c?.peers.length ?? 0);
  const remoteActive = useSlice('ui.connect', (c) => Boolean(c?.activeTargetId));

  const cls = [
    'npb-btn',
    'cn-trigger',
    remoteActive && 'is-remote',
    !remoteActive && peerCount > 0 && 'is-connected',
    open && 'is-open',
  ]
    .filter(Boolean)
    .join(' ');

  return (
    <button
      type="button"
      data-ui="player-connect"
      data-state={open ? 'open' : 'closed'}
      aria-expanded={open}
      aria-label="Устройства (Connect)"
      title={
        remoteActive
          ? 'Управление телефоном активно'
          : peerCount > 0
            ? `Подключено устройств: ${peerCount}`
            : 'Подключить телефон (Connect)'
      }
      className={cls}
      onClick={() => void rpc('connect.toggle').catch(() => {})}
    >
      <ConnectIcon size={16} />
      {peerCount > 0 && <span className="cn-trigger__dot" aria-hidden="true" />}
    </button>
  );
});
