import { memo, useCallback, useState } from 'react';
import { createPortal } from 'react-dom';
import { rpc, useSlice } from '../core';
import type { ConnectPeerInfo } from '../core/gen/rpc';
import { NextIcon, PauseIcon, PlayIcon, PrevIcon } from '../ui';
import './connect.css';

function portalRoot(): HTMLElement {
  return document.getElementById('portal-root') ?? document.body;
}

function DesktopSvg() {
  return (
    <svg
      width="17"
      height="17"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.9"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <rect x="2" y="3" width="20" height="14" rx="2.5" />
      <path d="M8 21h8" />
      <path d="M12 17v4" />
    </svg>
  );
}

function PhoneSvg() {
  return (
    <svg
      width="17"
      height="17"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.9"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <rect x="6" y="2" width="12" height="20" rx="2.5" />
      <circle cx="12" cy="18" r="0.9" fill="currentColor" stroke="none" />
    </svg>
  );
}

function formatPin(pin: string): string {
  if (pin.length === 6) {
    return `${pin.slice(0, 3)} ${pin.slice(3)}`;
  }
  return pin;
}

const PeerRow = memo(function PeerRow({
  peer,
  active,
}: {
  peer: ConnectPeerInfo;
  active: boolean;
}) {
  const sendCmd = useCallback(
    (action: string, extra?: { volume?: number }) => {
      void rpc('connect.remote_cmd', {
        peerId: peer.id,
        action,
        positionMs: null,
        volume: extra?.volume ?? null,
        on: null,
        mode: null,
      }).catch(() => {});
    },
    [peer.id],
  );

  const trackLabel = peer.state.track
    ? `${peer.state.track.artist} — ${peer.state.track.title}`
    : 'Ничего не играет';

  return (
    <div className={active ? 'cn-device is-active' : 'cn-device'}>
      <div className="cn-device__row">
        <button
          type="button"
          className="cn-device__main"
          onClick={() => void rpc('connect.select_target', { peerId: peer.id }).catch(() => {})}
        >
          <span className="cn-device__icon">
            <PhoneSvg />
          </span>
          <span className="cn-device__info">
            <span className="cn-device__name">
              {peer.name}
              {active ? ' · Активно' : ''}
            </span>
            <span className="cn-device__sub">{trackLabel}</span>
          </span>
        </button>
      </div>

      <div className="cn-mini-controls">
        <button
          type="button"
          className="cn-btn cn-btn--icon"
          title="Предыдущий трек"
          onClick={() => sendCmd('prev')}
        >
          <PrevIcon size={13} />
        </button>
        <button
          type="button"
          className="cn-btn cn-btn--icon"
          title={peer.state.playing ? 'Пауза' : 'Воспроизвести'}
          onClick={() => sendCmd('toggle')}
        >
          {peer.state.playing ? <PauseIcon size={13} /> : <PlayIcon size={13} />}
        </button>
        <button
          type="button"
          className="cn-btn cn-btn--icon"
          title="Следующий трек"
          onClick={() => sendCmd('next')}
        >
          <NextIcon size={13} />
        </button>
        <input
          type="range"
          min={0}
          max={100}
          value={peer.state.volume}
          aria-label="Громкость на телефоне"
          className="cn-vol-range"
          onChange={(e) => sendCmd('volume', { volume: Number(e.target.value) })}
        />
      </div>

      <div className="cn-device__actions">
        <button
          type="button"
          className="cn-btn cn-btn--accent"
          onClick={() => void rpc('connect.transfer', { peerId: peer.id }).catch(() => {})}
        >
          Перенести сюда
        </button>
        {!active && (
          <button
            type="button"
            className="cn-btn"
            onClick={() => void rpc('connect.select_target', { peerId: peer.id }).catch(() => {})}
          >
            Управлять этим устройством
          </button>
        )}
      </div>
    </div>
  );
});

export const ConnectHost = memo(function ConnectHost() {
  const connect = useSlice('ui.connect', (c) => c);
  const localTrack = useSlice('ui.player_track', (t) =>
    t?.urn ? `${t.artist} — ${t.title}` : 'Ничего не играет',
  );
  const [copied, setCopied] = useState(false);

  const close = useCallback(() => {
    void rpc('connect.set_open', { open: false }).catch(() => {});
  }, []);

  const copyPairLink = useCallback(() => {
    const url = connect?.pairUrl;
    if (!url) return;
    void navigator.clipboard
      ?.writeText(url)
      .then(() => {
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1800);
      })
      .catch(() => {});
  }, [connect?.pairUrl]);

  if (!connect?.open) return null;

  const isLocalActive = !connect.activeTargetId;

  return createPortal(
    <div
      className="cn-overlay"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) close();
      }}
    >
      <div className="cn-popover" role="dialog" aria-modal="false" aria-label="Устройства Connect">
        <div className="cn-head">
          <span className="cn-head__title">Устройства</span>
          <span className={connect.running ? 'cn-head__status is-live' : 'cn-head__status'}>
            {connect.running ? 'Wi-Fi активен' : 'Выключено'}
          </span>
        </div>

        <div className="cn-section">
          <div className="cn-section__label">Активное устройство</div>
          <div className={isLocalActive ? 'cn-device is-active' : 'cn-device'}>
            <div className="cn-device__row">
              <button
                type="button"
                className="cn-device__main"
                onClick={() => void rpc('connect.select_target', { peerId: null }).catch(() => {})}
              >
                <span className="cn-device__icon">
                  <DesktopSvg />
                </span>
                <span className="cn-device__info">
                  <span className="cn-device__name">
                    {connect.deviceName} (этот ПК)
                    {isLocalActive ? ' · Активно' : ''}
                  </span>
                  <span className="cn-device__sub">{localTrack}</span>
                </span>
              </button>
            </div>
            {!isLocalActive && (
              <div className="cn-device__actions">
                <button
                  type="button"
                  className="cn-btn cn-btn--accent"
                  onClick={() => void rpc('connect.transfer', { peerId: null }).catch(() => {})}
                >
                  Перенести трек на ПК
                </button>
                <button
                  type="button"
                  className="cn-btn"
                  onClick={() =>
                    void rpc('connect.select_target', { peerId: null }).catch(() => {})
                  }
                >
                  Вернуться к ПК
                </button>
              </div>
            )}
          </div>

          {connect.peers.length === 0 ? (
            <div className="cn-empty">
              Телефон не подключён. Открой SoundCloud на Android в той же Wi-Fi сети → «Устройства».
            </div>
          ) : (
            connect.peers.map((peer) => (
              <PeerRow key={peer.id} peer={peer} active={connect.activeTargetId === peer.id} />
            ))
          )}
        </div>

        <div className="cn-section">
          <div className="cn-section__label">Подключение по домашнему Wi-Fi</div>
          <div className="cn-pair">
            <label className="cn-pair__toggle">
              <span>Принимать подключения</span>
              <input
                type="checkbox"
                checked={connect.enabled}
                onChange={(e) =>
                  void rpc('connect.set_enabled', { enabled: e.target.checked }).catch(() => {})
                }
              />
            </label>

            {connect.enabled && (
              <>
                <div className="cn-pin-box">
                  <div>
                    <div className="cn-pair__meta">PIN-код для телефона</div>
                    <div className="cn-pin-code">{formatPin(connect.pin)}</div>
                  </div>
                  <button
                    type="button"
                    className="cn-btn"
                    onClick={() =>
                      void rpc('connect.regen_pin', { resetPaired: false }).catch(() => {})
                    }
                  >
                    Новый PIN
                  </button>
                </div>

                {connect.lanIp && (
                  <div className="cn-pair__meta">
                    Адрес в сети:{' '}
                    <span className="cn-pair__addr">
                      {connect.lanIp}:{connect.port}
                    </span>
                  </div>
                )}

                {connect.error && <div className="cn-pair__meta">Ошибка: {connect.error}</div>}

                <div className="cn-device__actions">
                  {connect.pairUrl && (
                    <button type="button" className="cn-btn" onClick={copyPairLink}>
                      {copied ? 'Ссылка скопирована' : 'Копировать ссылку'}
                    </button>
                  )}
                  <button
                    type="button"
                    className="cn-btn"
                    onClick={() =>
                      void rpc('connect.regen_pin', { resetPaired: true }).catch(() => {})
                    }
                  >
                    Сбросить спаривание
                  </button>
                </div>
              </>
            )}
          </div>
        </div>
      </div>
    </div>,
    portalRoot(),
  );
});
