import { memo, useCallback } from 'react';
import { rpc, useSlice } from '../core';
import { NextIcon, PauseIcon, PlayIcon, PrevIcon } from '../ui';
import './connect.css';

export const RemoteDeviceBar = memo(function RemoteDeviceBar() {
  const activePeer = useSlice('ui.connect', (c) => {
    if (!c?.activeTargetId) return null;
    return c.peers.find((p) => p.id === c.activeTargetId) ?? null;
  });

  const sendCmd = useCallback(
    (action: string) => {
      if (!activePeer) return;
      void rpc('connect.remote_cmd', {
        peerId: activePeer.id,
        action,
        positionMs: null,
        volume: null,
        on: null,
        mode: null,
      }).catch(() => {});
    },
    [activePeer],
  );

  if (!activePeer) return null;

  const trackText = activePeer.state.track
    ? `${activePeer.state.track.artist} — ${activePeer.state.track.title}`
    : 'Выбери любой трек на ПК — он заиграет на телефоне';

  return (
    <div className="cn-remote-strip" data-ui="connect-remote-strip">
      <div className="cn-remote-strip__left">
        <span className="cn-remote-strip__dot" aria-hidden="true" />
        <span className="cn-remote-strip__label">На телефоне ({activePeer.name}):</span>
        <span className="cn-remote-strip__track">{trackText}</span>
      </div>
      <div className="cn-remote-strip__right">
        <button
          type="button"
          className="cn-btn cn-btn--icon"
          title="Предыдущий на телефоне"
          onClick={() => sendCmd('prev')}
        >
          <PrevIcon size={12} />
        </button>
        <button
          type="button"
          className="cn-btn cn-btn--icon"
          title={activePeer.state.playing ? 'Пауза на телефоне' : 'Играть на телефоне'}
          onClick={() => sendCmd('toggle')}
        >
          {activePeer.state.playing ? <PauseIcon size={12} /> : <PlayIcon size={12} />}
        </button>
        <button
          type="button"
          className="cn-btn cn-btn--icon"
          title="Следующий на телефоне"
          onClick={() => sendCmd('next')}
        >
          <NextIcon size={12} />
        </button>
        <button
          type="button"
          className="cn-btn cn-btn--accent"
          onClick={() => void rpc('connect.transfer', { peerId: null }).catch(() => {})}
        >
          На ПК
        </button>
        <button
          type="button"
          className="cn-btn"
          title="Вернуться к локальному управлению ПК"
          onClick={() => void rpc('connect.select_target', { peerId: null }).catch(() => {})}
        >
          ✕
        </button>
      </div>
    </div>
  );
});
