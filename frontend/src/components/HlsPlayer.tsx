import { useEffect, useRef, useState } from 'react';
import videojs from 'video.js';
import 'video.js/dist/video-js.css';
import { AlertTriangle, RefreshCw } from 'lucide-react';
import { streamApi } from '../services/api';

interface HlsPlayerProps {
  cameraId: string;
  streamProfile: 'main' | 'sub';
  onReady?: () => void;
  onError?: (message: string) => void;
}

export default function HlsPlayer({
  cameraId,
  streamProfile,
  onReady,
  onError,
}: HlsPlayerProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const playerRef = useRef<ReturnType<typeof videojs> | null>(null);
  const onReadyRef = useRef(onReady);
  onReadyRef.current = onReady;
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;

  const [statusText, setStatusText] = useState<'loading' | 'playing' | 'error'>('loading');
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [retryToken, setRetryToken] = useState(0);

  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    setStatusText('loading');
    setErrorMessage(null);

    const videoEl = document.createElement('video-js');
    videoEl.classList.add('vjs-default-skin', 'w-full', 'h-full');
    videoEl.setAttribute('playsinline', '');
    container.innerHTML = '';
    container.appendChild(videoEl);

    const srcUrl = streamApi.hlsUrl(cameraId, streamProfile);
    const player = videojs(videoEl, {
      autoplay: true,
      muted: true,
      controls: false,
      fluid: false,
      liveui: true,
      html5: {
        vhs: {
          overrideNative: true,
          enableLowInitialPlaylist: true,
        },
      },
      sources: [
        {
          src: srcUrl,
          type: 'application/vnd.apple.mpegurl',
        },
      ],
    });

    playerRef.current = player;

    player.on('playing', () => {
      setStatusText('playing');
      setErrorMessage(null);
      onReadyRef.current?.();
    });

    player.on('error', () => {
      const err = player.error();
      const msg = err?.message || 'HLS playback error';
      setStatusText('error');
      setErrorMessage(msg);
      onErrorRef.current?.(msg);
    });

    return () => {
      if (playerRef.current && !playerRef.current.isDisposed()) {
        playerRef.current.dispose();
        playerRef.current = null;
      }
    };
  }, [cameraId, streamProfile, retryToken]);

  return (
    <div className="relative w-full h-full bg-black">
      <div ref={containerRef} className="w-full h-full [&_.video-js]:w-full [&_.video-js]:h-full [&_video]:object-cover" />
      {statusText === 'loading' && (
        <div className="absolute top-2 right-2 bg-black/70 text-amber-300 text-[10px] px-1.5 py-0.5 rounded font-mono pointer-events-none">
          HLS Loading...
        </div>
      )}
      {statusText === 'error' && (
        <div className="absolute inset-0 flex flex-col items-center justify-center bg-black/90 text-zinc-300 gap-1.5 p-2 text-center z-10">
          <AlertTriangle size={18} className="text-red-400" />
          <p className="text-[11px] font-medium text-red-400 truncate max-w-[90%]" title={errorMessage ?? undefined}>
            {errorMessage || 'HLS playback error'}
          </p>
          <button
            type="button"
            className="btn-secondary btn-sm text-[10px] py-0.5 px-2 inline-flex items-center gap-1"
            onClick={(e) => {
              e.stopPropagation();
              setRetryToken((t) => t + 1);
            }}
          >
            <RefreshCw size={10} /> Retry HLS
          </button>
        </div>
      )}
    </div>
  );
}
