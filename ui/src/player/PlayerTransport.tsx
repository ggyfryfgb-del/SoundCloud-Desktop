import { memo } from 'react';
import { rpc, useSlice } from '../core';
import { useT } from '../i18n';
import {
  IconButton,
  NextIcon,
  PauseIcon,
  PlayIcon,
  PrevIcon,
  RepeatIcon,
  ShuffleIcon,
} from '../ui';

export const ShuffleBtn = memo(function ShuffleBtn() {
  const t = useT();
  const shuffle = useSlice('player.queue', (q) => q?.shuffle ?? false);
  return (
    <IconButton
      variant="ghost"
      size="md"
      round
      active={shuffle}
      aria-pressed={shuffle}
      aria-label={t('shuffle')}
      title={t('shuffle')}
      data-ui="player-shuffle"
      className="npb-btn"
      icon={<ShuffleIcon size={15} />}
      onClick={() => void rpc('player.toggle_shuffle').catch(() => {})}
    />
  );
});

export const RepeatBtn = memo(function RepeatBtn() {
  const t = useT();
  const repeat = useSlice('player.queue', (q) => q?.repeat ?? 'off');
  const active = repeat !== 'off';
  const label = repeat === 'one' ? t('repeatOne') : t('repeat');
  return (
    <IconButton
      variant="ghost"
      size="md"
      round
      active={active}
      aria-pressed={active}
      aria-label={label}
      title={label}
      data-ui="player-repeat"
      className="npb-btn"
      icon={<RepeatIcon size={15} one={repeat === 'one'} />}
      onClick={() => void rpc('player.toggle_repeat').catch(() => {})}
    />
  );
});

export const PlayPauseBtn = memo(function PlayPauseBtn() {
  const t = useT();
  const localPlaying = useSlice('player.now', (n) => n?.playing ?? false);
  const remotePeer = useSlice('ui.connect', (c) =>
    c?.activeTargetId ? (c.peers.find((p) => p.id === c.activeTargetId) ?? null) : null,
  );
  const playing = remotePeer ? remotePeer.state.playing : localPlaying;
  const label = playing ? t('pause') : t('play');

  return (
    <button
      type="button"
      className="npb-play"
      data-ui="play-button"
      aria-label={label}
      title={label}
      onClick={() => {
        if (remotePeer) {
          void rpc('connect.remote_cmd', {
            peerId: remotePeer.id,
            action: 'toggle',
            positionMs: null,
            volume: null,
            on: null,
            mode: null,
          }).catch(() => {});
          return;
        }
        void rpc('player.toggle').catch(() => {});
      }}
    >
      {playing ? <PauseIcon size={18} /> : <PlayIcon size={18} />}
    </button>
  );
});

export const PlayerTransport = memo(function PlayerTransport() {
  const t = useT();
  const remotePeerId = useSlice('ui.connect', (c) => c?.activeTargetId ?? null);
  const sendRemoteOrLocal = (action: 'prev' | 'next') => {
    if (remotePeerId) {
      void rpc('connect.remote_cmd', {
        peerId: remotePeerId,
        action,
        positionMs: null,
        volume: null,
        on: null,
        mode: null,
      }).catch(() => {});
      return;
    }
    void rpc(action === 'prev' ? 'player.prev' : 'player.next').catch(() => {});
  };
  return (
    <div className="npb-transport" data-ui="player-transport">
      <div data-ui="player-zone" data-zone="before" className="npb-near">
        <ShuffleBtn />
      </div>
      <IconButton
        variant="ghost"
        size="md"
        round
        aria-label={t('prev')}
        title={t('prev')}
        className="npb-btn"
        icon={<PrevIcon size={17} />}
        onClick={() => sendRemoteOrLocal('prev')}
      />
      <PlayPauseBtn />
      <IconButton
        variant="ghost"
        size="md"
        round
        aria-label={t('next')}
        title={t('next')}
        className="npb-btn"
        icon={<NextIcon size={17} />}
        onClick={() => sendRemoteOrLocal('next')}
      />
      <div data-ui="player-zone" data-zone="after" className="npb-near">
        <RepeatBtn />
      </div>
    </div>
  );
});
