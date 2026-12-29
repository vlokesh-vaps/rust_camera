import { useEffect, useRef, useState, useCallback } from 'react';
import {
  AlertTriangle,
  Loader2,
  RefreshCw,
  Maximize2,
} from 'lucide-react';
import { streamApi } from '../services/api';
import HlsPlayer from './HlsPlayer';

export interface PlayerTelemetry {
  cameraId: string;
  cameraName: string;
  streamProfile: 'main' | 'sub';
  connectionState: 'idle' | 'connecting' | 'connected' | 'reconnecting' | 'offline';
  decodedFps: number;
  framesDecoded: number;
  framesDropped: number;
  bytesReceived: number;
  bitrateKbps: number;
  width: number;
  height: number;
  errorMessage: string | null;
  updatedAt: number;
}

const playerTelemetryMap = new Map<string, PlayerTelemetry>();

export function getPlayerTelemetrySnapshot(): PlayerTelemetry[] {
  return Array.from(playerTelemetryMap.values());
}

interface WebRtcPlayerProps {
  cameraId: string;
  cameraName: string;
  ipAddress: string;
  rtspPort: number;
  streamProfile: 'main' | 'sub';
  isOnline: boolean;
  isEnabled?: boolean;
  isActive?: boolean;
  isPageActive?: boolean;
  onToggleProfile?: () => void;
  onToggleFullscreen?: () => void;
  onRemove?: () => void;
  slotNumber?: number;
  isCompact?: boolean;
  isUltraCompact?: boolean;
  isNano?: boolean;
}

const FAST_RETRY_ATTEMPTS = 6;
const STALL_POLL_MS = 4000;
const STALL_THRESHOLD_MS = 18000;
const DENSE_STALL_THRESHOLD_MS = 26000;
const STALL_REQUIRED_TICKS = 4;
const FRAME_START_TIMEOUT_MS = 10000;
const DENSE_FRAME_START_TIMEOUT_MS = 20000;
const DISCONNECT_GRACE_MS = 4000;
const WHEP_TIMEOUT_MS = 12000;
const DENSE_WHEP_TIMEOUT_MS = 20000;
const MAX_CONCURRENT_WHEP = 4;

function formatWhepErrorReason(status: number, rawBody: string): { message: string; isInitializing: boolean } {
  let parsed = rawBody.trim();
  try {
    const json = JSON.parse(rawBody);
    if (json && typeof json.error === 'string') parsed = json.error;
    else if (json && typeof json.message === 'string') parsed = json.message;
  } catch {}

  if (status === 503 || status === 404) {
    return {
      message: parsed && parsed !== 'Stream initializing' ? parsed : 'Stream initializing on server',
      isInitializing: true,
    };
  }
  if (status === 400) {
    if (parsed.toLowerCase().includes('codec')) {
      return { message: 'Unsupported codec (H.265 fallback failed)', isInitializing: false };
    }
    return { message: parsed ? `Codec/SDP error: ${parsed}` : 'WHEP SDP rejected (HTTP 400)', isInitializing: false };
  }
  if (status >= 500) {
    return { message: parsed ? `Media server error (${status}): ${parsed}` : `Media server error (HTTP ${status})`, isInitializing: false };
  }
  return { message: parsed ? `HTTP ${status}: ${parsed}` : `WHEP failed (HTTP ${status})`, isInitializing: false };
}

// Module-level semaphore to prevent 66-80 simultaneous POST /whep calls from starving
// the browser's 6-connection-per-origin HTTP/1.1 pool.
let activeWhepOffers = 0;
const whepWaitQueue: Array<() => void> = [];

function acquireWhepSlot(signal: AbortSignal): Promise<void> {
  if (signal.aborted) {
    return Promise.reject(new DOMException('Aborted', 'AbortError'));
  }
  if (activeWhepOffers < MAX_CONCURRENT_WHEP) {
    activeWhepOffers += 1;
    return Promise.resolve();
  }
  return new Promise<void>((resolve, reject) => {
    const onAbort = () => {
      const idx = whepWaitQueue.indexOf(grant);
      if (idx !== -1) whepWaitQueue.splice(idx, 1);
      reject(new DOMException('Aborted', 'AbortError'));
    };
    const grant = () => {
      signal.removeEventListener('abort', onAbort);
      activeWhepOffers += 1;
      resolve();
    };
    signal.addEventListener('abort', onAbort, { once: true });
    whepWaitQueue.push(grant);
  });
}

function releaseWhepSlot() {
  activeWhepOffers = Math.max(0, activeWhepOffers - 1);
  const next = whepWaitQueue.shift();
  if (next) next();
}

export default function WebRtcPlayer({
  cameraId,
  cameraName,
  ipAddress,
  rtspPort,
  streamProfile,
  isOnline,
  isEnabled = true,
  isActive = true,
  isPageActive = true,
  onToggleProfile,
  onToggleFullscreen,
  onRemove,
  slotNumber,
  isCompact = false,
  isUltraCompact = false,
  isNano = false,
}: WebRtcPlayerProps) {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const pcRef = useRef<RTCPeerConnection | null>(null);
  const sessionUrlRef = useRef<string | null>(null);
  const staggerTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const retryTimeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const stallIntervalRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const stallStartTimeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const frameTimeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const disconnectGraceTimeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const videoFrameCallbackIdRef = useRef<number | null>(null);
  const abortControllerRef = useRef<AbortController | null>(null);
  const attemptIdRef = useRef<number>(0);
  const retryCountRef = useRef<number>(0);
  const firstFrameConfirmedRef = useRef<boolean>(false);
  const lastFrameTimestampRef = useRef<number>(0);
  const isActiveRef = useRef<boolean>(isActive);
  isActiveRef.current = isActive;
  const isEnabledRef = useRef<boolean>(isEnabled);
  isEnabledRef.current = isEnabled;
  const isPageActiveRef = useRef<boolean>(isPageActive);
  isPageActiveRef.current = isPageActive;
  const isOnlineRef = useRef<boolean>(isOnline);
  isOnlineRef.current = isOnline;
  const isCompactRef = useRef<boolean>(isCompact);
  const [hlsMode, setHlsMode] = useState<boolean>(false);
  isCompactRef.current = isCompact;
  const isNanoRef = useRef<boolean>(isNano);
  isNanoRef.current = isNano;
  const slotNumberRef = useRef<number | undefined>(slotNumber);
  slotNumberRef.current = slotNumber;
  const cameraNameRef = useRef<string>(cameraName);
  cameraNameRef.current = cameraName;
  const lastFramesRef = useRef<{ frames: number; dropped: number; bytes: number; ts: number; stallTicks: number }>({
    frames: 0,
    dropped: 0,
    bytes: 0,
    ts: 0,
    stallTicks: 0,
  });

  const [connectionState, setConnectionState] = useState<
    'idle' | 'connecting' | 'connected' | 'reconnecting' | 'offline'
  >('idle');
  const connectionStateRef = useRef(connectionState);
  connectionStateRef.current = connectionState;
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [retryCount, setRetryCount] = useState(0);

  const telemetryKey = `${cameraId}:${streamProfile}`;

  const updateTelemetry = useCallback(
    (partial: Partial<PlayerTelemetry>) => {
      const prev = playerTelemetryMap.get(telemetryKey);
      playerTelemetryMap.set(telemetryKey, {
        cameraId,
        cameraName: cameraNameRef.current,
        streamProfile,
        connectionState: connectionStateRef.current,
        decodedFps: prev?.decodedFps ?? 0,
        framesDecoded: prev?.framesDecoded ?? 0,
        framesDropped: prev?.framesDropped ?? 0,
        bytesReceived: prev?.bytesReceived ?? 0,
        bitrateKbps: prev?.bitrateKbps ?? 0,
        width: prev?.width ?? 0,
        height: prev?.height ?? 0,
        errorMessage: prev?.errorMessage ?? null,
        updatedAt: Date.now(),
        ...partial,
      });
    },
    [cameraId, streamProfile, telemetryKey]
  );

  const clearAttemptResources = useCallback(() => {
    attemptIdRef.current += 1;
    firstFrameConfirmedRef.current = false;
    lastFrameTimestampRef.current = 0;

    if (staggerTimerRef.current) {
      clearTimeout(staggerTimerRef.current);
      staggerTimerRef.current = null;
    }

    if (stallStartTimeoutRef.current) {
      clearTimeout(stallStartTimeoutRef.current);
      stallStartTimeoutRef.current = null;
    }

    if (stallIntervalRef.current) {
      clearInterval(stallIntervalRef.current);
      stallIntervalRef.current = null;
    }

    if (frameTimeoutRef.current) {
      clearTimeout(frameTimeoutRef.current);
      frameTimeoutRef.current = null;
    }

    if (disconnectGraceTimeoutRef.current) {
      clearTimeout(disconnectGraceTimeoutRef.current);
      disconnectGraceTimeoutRef.current = null;
    }

    if (
      videoFrameCallbackIdRef.current !== null &&
      videoRef.current &&
      'cancelVideoFrameCallback' in videoRef.current
    ) {
      try {
        (videoRef.current as any).cancelVideoFrameCallback(videoFrameCallbackIdRef.current);
      } catch {}
      videoFrameCallbackIdRef.current = null;
    }

    if (abortControllerRef.current) {
      abortControllerRef.current.abort();
      abortControllerRef.current = null;
    }

    if (sessionUrlRef.current) {
      const deleteUrl = sessionUrlRef.current;
      sessionUrlRef.current = null;
      console.info('[WebRtcPlayer]', {
        event: 'session_delete',
        cameraId,
        streamProfile,
      });
      fetch(deleteUrl, { method: 'DELETE' }).catch(() => {});
    }

    if (pcRef.current) {
      pcRef.current.ontrack = null;
      pcRef.current.onicecandidate = null;
      pcRef.current.oniceconnectionstatechange = null;
      pcRef.current.onconnectionstatechange = null;
      pcRef.current.close();
      pcRef.current = null;
    }

    if (videoRef.current && videoRef.current.srcObject) {
      const stream = videoRef.current.srcObject as MediaStream;
      stream.getTracks().forEach((track) => track.stop());
      videoRef.current.srcObject = null;
    }

    lastFramesRef.current = { frames: 0, dropped: 0, bytes: 0, ts: 0, stallTicks: 0 };
  }, [cameraId, streamProfile]);

  const cleanupWebRtc = useCallback(() => {
    if (retryTimeoutRef.current) {
      clearTimeout(retryTimeoutRef.current);
      retryTimeoutRef.current = null;
    }
    clearAttemptResources();
    playerTelemetryMap.delete(telemetryKey);
  }, [clearAttemptResources, telemetryKey]);

  const connectWebRtcRef = useRef<() => void>(() => {});

  const scheduleRetry = useCallback(
    (reason: string, fastRetry = false) => {
      if (!isActiveRef.current || !isEnabledRef.current) return;
      // Enforce strictly one retry timer per player and tear down stale connection/requests immediately
      if (retryTimeoutRef.current) return;

      clearAttemptResources();

      const nextCount = retryCountRef.current + 1;
      retryCountRef.current = nextCount;
      const nextState = nextCount > FAST_RETRY_ATTEMPTS ? 'offline' : 'reconnecting';
      setRetryCount(nextCount);
      setErrorMessage(reason);
      setConnectionState(nextState);
      updateTelemetry({
        connectionState: nextState,
        decodedFps: 0,
        bitrateKbps: 0,
        errorMessage: reason,
      });

      const baseDelay =
        fastRetry && nextCount <= FAST_RETRY_ATTEMPTS
          ? Math.min(600 + (nextCount - 1) * 400, 2500)
          : Math.min(2000 * Math.pow(1.4, Math.min(nextCount - 1, 6)), 15000);
      const jitter = (Math.random() * 0.25 + 0.85) * baseDelay;

      console.warn('[WebRtcPlayer]', {
        event: 'retry_scheduled',
        cameraId,
        streamProfile,
        retryCount: nextCount,
        delayMs: Math.round(jitter),
        reason,
      });

      retryTimeoutRef.current = setTimeout(() => {
        retryTimeoutRef.current = null;
        if (isActiveRef.current && isEnabledRef.current) {
          connectWebRtcRef.current();
        }
      }, jitter);
    },
    [cameraId, streamProfile, clearAttemptResources, updateTelemetry]
  );

  const confirmDecodedFrame = useCallback(
    (attemptId: number, source: string) => {
      if (attemptIdRef.current !== attemptId) return;
      const now = Date.now();
      lastFrameTimestampRef.current = now;

      if (!firstFrameConfirmedRef.current) {
        firstFrameConfirmedRef.current = true;
        if (frameTimeoutRef.current) {
          clearTimeout(frameTimeoutRef.current);
          frameTimeoutRef.current = null;
        }
        if (retryTimeoutRef.current) {
          clearTimeout(retryTimeoutRef.current);
          retryTimeoutRef.current = null;
        }
        if (
          videoFrameCallbackIdRef.current !== null &&
          videoRef.current &&
          'cancelVideoFrameCallback' in videoRef.current
        ) {
          try {
            (videoRef.current as any).cancelVideoFrameCallback(videoFrameCallbackIdRef.current);
          } catch {}
          videoFrameCallbackIdRef.current = null;
        }
        retryCountRef.current = 0;
        setRetryCount(0);
        setErrorMessage(null);
        setConnectionState('connected');
        updateTelemetry({
          connectionState: 'connected',
          width: videoRef.current?.videoWidth ?? 0,
          height: videoRef.current?.videoHeight ?? 0,
          errorMessage: null,
        });
        console.info('[WebRtcPlayer]', {
          event: 'first_decoded_frame',
          cameraId,
          streamProfile,
          source,
          width: videoRef.current?.videoWidth ?? 0,
          height: videoRef.current?.videoHeight ?? 0,
          timestamp: now,
        });
      }
    },
    [cameraId, streamProfile, updateTelemetry]
  );

  const connectWebRtc = useCallback(async () => {
    if (!isActiveRef.current || !isEnabledRef.current) return;

    if (retryTimeoutRef.current) {
      clearTimeout(retryTimeoutRef.current);
      retryTimeoutRef.current = null;
    }
    clearAttemptResources();
    const currentAttempt = attemptIdRef.current;

    const nextInitialState = connectionStateRef.current === 'offline' ? 'offline' : 'connecting';
    setConnectionState(nextInitialState);
    setErrorMessage(null);
    updateTelemetry({ connectionState: nextInitialState, errorMessage: null });

    try {
      const pc = new RTCPeerConnection({
        iceServers: [],
        bundlePolicy: 'max-bundle',
      });
      pcRef.current = pc;

      const pendingCandidates: RTCIceCandidate[] = [];

      pc.onicecandidate = (event) => {
        if (!event.candidate || !event.candidate.candidate || attemptIdRef.current !== currentAttempt) return;
        if (sessionUrlRef.current) {
          fetch(sessionUrlRef.current, {
            method: 'PATCH',
            headers: { 'Content-Type': 'application/trickle-ice-sdpfrag' },
            body: `a=${event.candidate.candidate}\r\n`,
          }).catch(() => {});
        } else {
          pendingCandidates.push(event.candidate);
        }
      };

      // H.264 default priority (fast zero-copy passthrough), H.265 fallback
      const transceiver = pc.addTransceiver('video', { direction: 'recvonly' });
      if ('RTCRtpReceiver' in window && 'getCapabilities' in RTCRtpReceiver) {
        const caps = RTCRtpReceiver.getCapabilities('video');
        if (caps && caps.codecs) {
          try {
            const sortedCodecs = [...caps.codecs].sort((a, b) => {
              const aMime = a.mimeType.toLowerCase();
              const bMime = b.mimeType.toLowerCase();
              if (aMime.includes('h264')) return -1;
              if (bMime.includes('h264')) return 1;
              if (aMime.includes('h265') || aMime.includes('hevc')) return -1;
              if (bMime.includes('h265') || bMime.includes('hevc')) return 1;
              return 0;
            });
            transceiver.setCodecPreferences(sortedCodecs);
          } catch {}
        }
      }

      pc.ontrack = (event) => {
        if (attemptIdRef.current !== currentAttempt) return;
        const videoEl = videoRef.current;
        if (videoEl && event.streams && event.streams[0]) {
          videoEl.srcObject = event.streams[0];
          videoEl.play().catch(() => {});

          if ('requestVideoFrameCallback' in videoEl) {
            const onFrame = (_now: number, metadata?: { presentedFrames?: number }) => {
              if (attemptIdRef.current !== currentAttempt || !videoRef.current) return;
              const hasDimensions = videoRef.current.videoWidth > 0 && videoRef.current.videoHeight > 0;
              const hasPresented = (metadata?.presentedFrames ?? 0) > 0;
              if (hasDimensions || hasPresented) {
                confirmDecodedFrame(currentAttempt, 'rvfc');
                return;
              }
              if (!firstFrameConfirmedRef.current) {
                videoFrameCallbackIdRef.current = (videoRef.current as any).requestVideoFrameCallback(onFrame);
              }
            };
            videoFrameCallbackIdRef.current = (videoEl as any).requestVideoFrameCallback(onFrame);
          }
        }
      };

      pc.onconnectionstatechange = () => {
        if (attemptIdRef.current !== currentAttempt) return;
        const state = pc.connectionState;
        if (state === 'connected') {
          if (disconnectGraceTimeoutRef.current) {
            clearTimeout(disconnectGraceTimeoutRef.current);
            disconnectGraceTimeoutRef.current = null;
          }
          if (!firstFrameConfirmedRef.current && !frameTimeoutRef.current) {
            const frameTimeoutMs = isNanoRef.current
              ? DENSE_FRAME_START_TIMEOUT_MS
              : FRAME_START_TIMEOUT_MS;
            frameTimeoutRef.current = setTimeout(() => {
              frameTimeoutRef.current = null;
              if (attemptIdRef.current === currentAttempt && !firstFrameConfirmedRef.current) {
                scheduleRetry('Video frame timeout (no frames decoded)', true);
              }
            }, frameTimeoutMs);
          }
        } else if (state === 'disconnected') {
          if (!disconnectGraceTimeoutRef.current) {
            disconnectGraceTimeoutRef.current = setTimeout(() => {
              disconnectGraceTimeoutRef.current = null;
              if (
                attemptIdRef.current === currentAttempt &&
                pcRef.current &&
                pcRef.current.connectionState === 'disconnected'
              ) {
                scheduleRetry('WebRTC peer disconnected', false);
              }
            }, DISCONNECT_GRACE_MS);
          }
        } else if (state === 'failed') {
          scheduleRetry('WebRTC connection failed', false);
        }
      };

      pc.oniceconnectionstatechange = () => {
        if (attemptIdRef.current !== currentAttempt) return;
        const iceState = pc.iceConnectionState;
        console.debug('[WebRtcPlayer]', {
          event: 'ice_state',
          cameraId,
          streamProfile,
          iceState,
        });
        if (iceState === 'failed') {
          scheduleRetry('ICE connection failed', false);
        }
      };

      // Staggered watchdog: confirms initial decoded frames, measures FPS/drops,
      // and avoids false reconnects when RTP bytes are arriving during browser/GPU throttling.
      const runWatchdogTick = async () => {
        if (attemptIdRef.current !== currentAttempt || !pcRef.current) return;
        if (!isActiveRef.current || !isEnabledRef.current) return;
        if (!isPageActiveRef.current || document.hidden) {
          lastFramesRef.current.stallTicks = 0;
          lastFrameTimestampRef.current = Date.now();
          return;
        }
        const isVideoPaused = Boolean(videoRef.current?.paused);
        if (isVideoPaused && videoRef.current?.srcObject) {
          videoRef.current.play().catch(() => {});
          lastFramesRef.current.stallTicks = 0;
          lastFrameTimestampRef.current = Date.now();
        }
        if (pcRef.current.connectionState !== 'connected') return;

        try {
          const stats = await pcRef.current.getStats();
          if (attemptIdRef.current !== currentAttempt) return;

          stats.forEach((report) => {
            if (report.type === 'inbound-rtp' && report.kind === 'video') {
              const frames = Number(report.framesDecoded ?? 0);
              const dropped = Number(report.framesDropped ?? 0);
              const bytes = Number(report.bytesReceived ?? 0);
              const now = Date.now();
              const prev = lastFramesRef.current;
              const dtSecs = prev.ts > 0 ? Math.max((now - prev.ts) / 1000, 0.5) : STALL_POLL_MS / 1000;

              if (frames > 0 && !firstFrameConfirmedRef.current) {
                confirmDecodedFrame(currentAttempt, 'rtp_stats');
              }

              const fps = prev.ts > 0 ? Math.round(((frames - prev.frames) / dtSecs) * 10) / 10 : 0;
              const kbps = prev.ts > 0 ? Math.round(((bytes - prev.bytes) * 8) / (dtSecs * 1000)) : 0;

              updateTelemetry({
                connectionState: firstFrameConfirmedRef.current ? 'connected' : connectionStateRef.current,
                decodedFps: Math.max(0, fps),
                framesDecoded: frames,
                framesDropped: dropped,
                bytesReceived: bytes,
                bitrateKbps: Math.max(0, kbps),
                width: videoRef.current?.videoWidth ?? Number(report.frameWidth ?? 0),
                height: videoRef.current?.videoHeight ?? Number(report.frameHeight ?? 0),
              });

              if (!firstFrameConfirmedRef.current) {
                prev.frames = frames;
                prev.dropped = dropped;
                prev.bytes = bytes;
                prev.ts = now;
                return;
              }

              // If either decoded frames OR incoming RTP bytes progressed (or video was browser-paused), the link is alive.
              if (isVideoPaused || frames > prev.frames || bytes > prev.bytes) {
                prev.frames = frames;
                prev.dropped = dropped;
                prev.bytes = bytes;
                prev.ts = now;
                prev.stallTicks = 0;
                lastFrameTimestampRef.current = now;
              } else {
                prev.ts = now;
                prev.stallTicks += 1;
                const stalledMs = now - lastFrameTimestampRef.current;
                const stallLimit =
                  isNanoRef.current || isCompactRef.current
                    ? DENSE_STALL_THRESHOLD_MS
                    : STALL_THRESHOLD_MS;
                if (prev.stallTicks >= STALL_REQUIRED_TICKS && stalledMs >= stallLimit) {
                  console.warn('[WebRtcPlayer]', {
                    event: 'watchdog_reconnect',
                    cameraId,
                    streamProfile,
                    stalledMs,
                    lastDecodedFrameTs: lastFrameTimestampRef.current,
                    framesDecoded: frames,
                    bytesReceived: bytes,
                  });
                  scheduleRetry('Stream stalled (no RTP packets or frames)', true);
                }
              }
            }
          });
        } catch {}
      };

      const initialPollOffset = Math.floor(Math.random() * 1500);
      stallStartTimeoutRef.current = setTimeout(() => {
        stallStartTimeoutRef.current = null;
        if (attemptIdRef.current !== currentAttempt) return;
        stallIntervalRef.current = setInterval(runWatchdogTick, STALL_POLL_MS);
      }, initialPollOffset);

      const offer = await pc.createOffer();
      if (attemptIdRef.current !== currentAttempt) return;
      await pc.setLocalDescription(offer);
      if (attemptIdRef.current !== currentAttempt) return;

      if (pc.iceGatheringState !== 'complete') {
        await new Promise<void>((resolve) => {
          const timeout = setTimeout(resolve, 50);
          const onStateChange = () => {
            if (pc.iceGatheringState === 'complete') {
              clearTimeout(timeout);
              pc.removeEventListener('icegatheringstatechange', onStateChange);
              resolve();
            }
          };
          pc.addEventListener('icegatheringstatechange', onStateChange);
        });
      }

      if (attemptIdRef.current !== currentAttempt) return;

      const sdpToSend = pc.localDescription?.sdp || offer.sdp || '';

      const controller = new AbortController();
      abortControllerRef.current = controller;
      const whepTimeoutMs = isNanoRef.current ? DENSE_WHEP_TIMEOUT_MS : WHEP_TIMEOUT_MS;
      let timedOut = false;

      const whepEndpoint = `/api/streams/${cameraId}/whep?stream=${streamProfile}`;
      console.info('[WebRtcPlayer]', {
        event: 'whep_request',
        cameraId,
        streamProfile,
        attempt: currentAttempt,
      });

      await acquireWhepSlot(controller.signal);
      let response: Response;
      const fetchTimeout = setTimeout(() => {
        timedOut = true;
        controller.abort();
      }, whepTimeoutMs);
      try {
        response = await fetch(whepEndpoint, {
          method: 'POST',
          headers: {
            'Content-Type': 'application/sdp',
          },
          body: sdpToSend,
          signal: controller.signal,
        });
      } catch (fetchErr: any) {
        if (timedOut) {
          throw new Error(`WHEP request timed out (${whepTimeoutMs / 1000}s)`);
        }
        throw fetchErr;
      } finally {
        clearTimeout(fetchTimeout);
        releaseWhepSlot();
      }

      if (attemptIdRef.current !== currentAttempt) return;

      console.info('[WebRtcPlayer]', {
        event: 'whep_response',
        cameraId,
        streamProfile,
        status: response.status,
      });

      if (!response.ok) {
        const errText = await response.text();
        const { message, isInitializing } = formatWhepErrorReason(response.status, errText);
        const err = new Error(message);
        (err as any).isInitializing = isInitializing;
        throw err;
      }

      const locationHeader = response.headers.get('Location');
      if (locationHeader) {
        sessionUrlRef.current = locationHeader;
        console.info('[WebRtcPlayer]', {
          event: 'session_created',
          cameraId,
          streamProfile,
        });
        for (const cand of pendingCandidates) {
          fetch(locationHeader, {
            method: 'PATCH',
            headers: { 'Content-Type': 'application/trickle-ice-sdpfrag' },
            body: `a=${cand.candidate}\r\n`,
          }).catch(() => {});
        }
        pendingCandidates.length = 0;
      }

      const answerSdp = await response.text();
      if (attemptIdRef.current !== currentAttempt) return;

      await pc.setRemoteDescription(
        new RTCSessionDescription({ type: 'answer', sdp: answerSdp })
      );
    } catch (err: any) {
      if (attemptIdRef.current !== currentAttempt) return;
      const isInit = Boolean(err?.isInitializing);
      const reason = err?.message || (isInit ? 'Stream initializing on server' : 'WebRTC connection failed');
      scheduleRetry(reason, isInit);
    }
  }, [cameraId, streamProfile, clearAttemptResources, scheduleRetry, confirmDecodedFrame, updateTelemetry]);

  connectWebRtcRef.current = connectWebRtc;

  // Staggered connection on mount / profile switch / active activation.
  // Tear down WebRTC immediately when switching to HLS fallback mode so both
  // engines never compete for bandwidth, CPU, or WHEP sessions.
  useEffect(() => {
    if (hlsMode) {
      cleanupWebRtc();
      return;
    }

    if (isActive && isEnabled) {
      const slotIdx = slotNumberRef.current ? slotNumberRef.current - 1 : 0;
      const stagger = Math.min(slotIdx * 35, 3500);
      if (stagger > 0) {
        staggerTimerRef.current = setTimeout(() => {
          staggerTimerRef.current = null;
          connectWebRtc();
        }, stagger);
      } else {
        connectWebRtc();
      }
    } else {
      cleanupWebRtc();
      if (!isEnabled) {
        setConnectionState('offline');
        setErrorMessage('Camera disabled');
      }
    }

    return () => {
      cleanupWebRtc();
    };
  }, [cameraId, streamProfile, isActive, isEnabled, hlsMode, connectWebRtc, cleanupWebRtc]);

  // Resume playback immediately when returning to the Live Matrix view
  useEffect(() => {
    if (isPageActive) {
      lastFramesRef.current.stallTicks = 0;
      lastFrameTimestampRef.current = Date.now();
      if (videoRef.current?.srcObject && videoRef.current.paused) {
        videoRef.current.play().catch(() => {});
      }
    }
  }, [isPageActive]);

  // Immediate recovery trigger when backend WebSocket marks camera back online
  const prevOnlineRef = useRef(isOnline);
  useEffect(() => {
    if (
      !prevOnlineRef.current &&
      isOnline &&
      isActive &&
      isEnabled &&
      connectionStateRef.current !== 'connected'
    ) {
      retryCountRef.current = 0;
      setRetryCount(0);
      connectWebRtcRef.current();
    }
    prevOnlineRef.current = isOnline;
  }, [isOnline, isActive, isEnabled]);

  const handleManualReconnect = (e: React.MouseEvent) => {
    e.stopPropagation();
    retryCountRef.current = 0;
    setRetryCount(0);
    setErrorMessage(null);
    if (!isOnlineRef.current) {
      streamApi.reconnect(cameraId).catch(() => {});
    }
    connectWebRtc();
  };

  return (
    <div className="relative w-full h-full bg-black flex items-center justify-center overflow-hidden select-none group/cell">
      {hlsMode ? (
        <HlsPlayer cameraId={cameraId} streamProfile={streamProfile} />
      ) : (
        <>
          <video
        ref={videoRef}
        autoPlay
        playsInline
        muted
        onPlaying={() => {
          const currentAttempt = attemptIdRef.current;
          if (!pcRef.current) return;
          pcRef.current
            .getStats()
            .then((stats) => {
              stats.forEach((report) => {
                if (report.type === 'inbound-rtp' && report.kind === 'video') {
                  if (Number(report.framesDecoded ?? 0) > 0) {
                    confirmDecodedFrame(currentAttempt, 'playing_stats');
                  }
                }
              });
            })
            .catch(() => {});
        }}
        className={`w-full h-full object-contain transition-opacity duration-300 ${
          connectionState === 'connected' ? 'opacity-100' : 'opacity-0'
        }`}
      />

      {connectionState === 'connecting' && (
        <div className="absolute inset-0 flex flex-col items-center justify-center bg-black/85 z-10 text-zinc-300 gap-1 p-1 text-center">
          <Loader2
            size={isNano ? 12 : isUltraCompact ? 16 : 24}
            className="animate-spin text-primary-500"
          />
          <p
            className={`${
              isNano ? 'text-[7px]' : isUltraCompact ? 'text-[9px]' : 'text-xs'
            } font-medium text-zinc-300`}
          >
            Connecting...
          </p>
          {!isUltraCompact && !isNano && (
            <p className="text-[10px] text-zinc-500 font-mono">
              {streamProfile.toUpperCase()} · {ipAddress}:{rtspPort}
            </p>
          )}
        </div>
      )}

      {connectionState === 'reconnecting' && (
        <div className="absolute inset-0 flex flex-col items-center justify-center bg-black/90 z-10 text-zinc-300 gap-1 p-1 text-center">
          <RefreshCw
            size={isNano ? 11 : isUltraCompact ? 14 : 20}
            className="animate-spin text-amber-500"
          />
          <p
            className={`${
              isNano ? 'text-[7px]' : isUltraCompact ? 'text-[8px]' : 'text-xs'
            } font-medium text-amber-400`}
            title={errorMessage ?? undefined}
          >
            Syncing ({retryCount})
          </p>
          {errorMessage && !isUltraCompact && !isNano && (
            <p className="text-[10px] text-zinc-400 max-w-[90%] truncate" title={errorMessage}>
              {errorMessage}
            </p>
          )}
          {!isNano && (
            <button
              type="button"
              className={`btn-secondary btn-sm ${
                isUltraCompact ? 'text-[8px] py-0 px-1.5' : 'text-[10px] py-0.5 px-2'
              } mt-0.5`}
              onClick={handleManualReconnect}
            >
              Retry
            </button>
          )}
        </div>
      )}

      {connectionState === 'offline' && (
        <div className="absolute inset-0 flex flex-col items-center justify-center bg-black/90 z-10 text-zinc-300 gap-1 p-1 text-center">
          <AlertTriangle
            size={isNano ? 12 : isUltraCompact ? 16 : 24}
            className="text-red-500 animate-pulse"
          />
          <p
            className={`${
              isNano ? 'text-[7px]' : isUltraCompact ? 'text-[8px]' : 'text-xs'
            } font-semibold text-red-400`}
            title={errorMessage ?? undefined}
          >
            {!isEnabled ? 'Disabled' : 'Offline / Retrying'}
          </p>
          {errorMessage && !isUltraCompact && !isNano && (
            <p className="text-[10px] text-zinc-400 max-w-[90%] truncate" title={errorMessage}>
              {errorMessage}
            </p>
          )}
          {isEnabled && (
            <div className="flex items-center gap-1 mt-0.5">
              <button
                type="button"
                className={`btn-secondary btn-sm ${
                  isNano
                    ? 'text-[7px] py-0 px-1'
                    : isUltraCompact
                    ? 'text-[8px] py-0 px-1.5'
                    : 'text-[10px] py-0.5 px-2.5'
                }`}
                onClick={handleManualReconnect}
              >
                <RefreshCw size={isNano ? 7 : 9} className="mr-0.5 inline" /> Retry Now
              </button>
              <button
                type="button"
                className={`btn-secondary btn-sm ${
                  isNano
                    ? 'text-[7px] py-0 px-1'
                    : isUltraCompact
                    ? 'text-[8px] py-0 px-1.5'
                    : 'text-[10px] py-0.5 px-2'
                }`}
                onClick={(e) => {
                  e.stopPropagation();
                  setHlsMode(true);
                }}
              >
                HLS
              </button>
            </div>
          )}
        </div>
      )}
        </>
      )}

      {/* Top Controls Overlay */}
      <div
        className={`absolute ${
          isNano ? 'top-0.5 left-0.5 right-0.5' : isUltraCompact ? 'top-1 left-1 right-1' : 'top-2 left-2 right-2'
        } flex items-center justify-between opacity-0 group-hover/cell:opacity-100 transition-opacity z-20 pointer-events-auto gap-1 overflow-hidden`}
      >
        <div className="flex items-center gap-1 min-w-0 flex-shrink">
          <span
            className={`${
              isNano
                ? 'text-[7px] px-0.5 py-0'
                : isUltraCompact
                ? 'text-[8px] px-1 py-0'
                : 'text-[9px] px-1.5 py-0.5'
            } rounded font-bold uppercase tracking-wider flex-shrink-0 ${
              connectionState === 'connected'
                ? 'bg-emerald-600/90 text-white shadow-sm'
                : isOnline
                ? 'bg-amber-600/90 text-white'
                : 'bg-red-600/90 text-white'
            }`}
          >
            {connectionState === 'connected' ? 'Live' : isOnline ? 'On' : 'Off'}
          </span>

          {onToggleProfile && (
            <button
              type="button"
              className={`${
                isNano
                  ? 'text-[7px] px-0.5 py-0'
                  : isUltraCompact
                  ? 'text-[8px] px-1 py-0'
                  : 'text-[9px] px-1.5 py-0.5'
              } rounded font-mono font-bold uppercase transition-colors flex-shrink-0 ${
                streamProfile === 'main'
                  ? 'bg-primary-600 text-white shadow'
                  : 'bg-zinc-850/90 text-zinc-300 hover:bg-zinc-700'
              }`}
              title="Toggle HD Main Stream / SD Substream"
              onClick={(e) => {
                e.stopPropagation();
                onToggleProfile();
              }}
            >
              {streamProfile === 'main' ? (isNano ? 'HD' : isUltraCompact ? 'HD' : 'HD 1080p') : (isNano ? 'SD' : isUltraCompact ? 'SD' : 'SD Sub')}
            </button>
          )}
        </div>

        <div className="flex items-center gap-1 flex-shrink-0">
          {!isNano && (
            <button
              type="button"
              className={`${
                isUltraCompact ? 'text-[8px] px-1 py-0' : 'text-[9px] px-1.5 py-0.5'
              } rounded font-mono font-bold uppercase transition-colors flex-shrink-0 ${
                hlsMode
                  ? 'bg-emerald-600 text-white shadow'
                  : 'bg-zinc-850/90 text-zinc-300 hover:bg-zinc-700'
              }`}
              title={hlsMode ? 'Switch back to WebRTC (WHEP)' : 'Switch to HLS (.m3u8) playback'}
              onClick={(e) => {
                e.stopPropagation();
                setHlsMode((v) => !v);
              }}
            >
              {hlsMode ? 'HLS' : 'RTC'}
            </button>
          )}

          {onToggleFullscreen && (
            <button
              type="button"
              className={`${
                isNano ? 'w-3.5 h-3.5' : isUltraCompact ? 'w-4 h-4' : 'w-5 h-5'
              } bg-zinc-800/90 hover:bg-zinc-700 text-zinc-200 rounded flex items-center justify-center text-xs transition-colors`}
              title="Solo Zoom (Double-Click)"
              onClick={(e) => {
                e.stopPropagation();
                onToggleFullscreen();
              }}
            >
              <Maximize2 size={isNano ? 7 : isUltraCompact ? 9 : 11} />
            </button>
          )}

          {onRemove && (
            <button
              type="button"
              className={`${
                isNano ? 'w-3.5 h-3.5' : isUltraCompact ? 'w-4 h-4' : 'w-5 h-5'
              } bg-red-600/80 hover:bg-red-600 text-white rounded flex items-center justify-center ${
                isNano ? 'text-[8px]' : 'text-xs'
              } transition-colors shadow`}
              title="Remove camera from slot"
              onClick={(e) => {
                e.stopPropagation();
                onRemove();
              }}
            >
              ✕
            </button>
          )}
        </div>
      </div>

      {/* Bottom Info Overlay */}
      <div
        className={`absolute ${
          isNano ? 'bottom-0.5 left-0.5 right-0.5' : isUltraCompact ? 'bottom-1 left-1 right-1' : 'bottom-2 left-2 right-2'
        } flex items-end justify-between opacity-0 group-hover/cell:opacity-100 transition-opacity z-20 pointer-events-none gap-1`}
      >
        <div className="min-w-0 pointer-events-auto bg-black/70 px-1 py-0.2 rounded backdrop-blur-sm">
          <p
            className={`text-white ${
              isNano ? 'text-[7px]' : isUltraCompact ? 'text-[9px]' : 'text-xs'
            } font-semibold drop-shadow truncate`}
          >
            {cameraName}
          </p>
          {!isUltraCompact && !isNano && (
            <p className="text-zinc-400 text-[10px] font-mono opacity-90">
              {ipAddress}:{rtspPort}
            </p>
          )}
        </div>
        {slotNumber !== undefined && (
          <span
            className={`${
              isNano ? 'text-[7px] px-0.5' : isUltraCompact ? 'text-[8px] px-0.5' : 'text-[10px] px-1'
            } text-zinc-400 font-mono bg-black/70 rounded flex-shrink-0 border border-zinc-800`}
          >
            #{slotNumber}
          </span>
        )}
      </div>

      {/* Permanent Status Dot */}
      <div
        className={`absolute ${
          isNano ? 'top-0.5 left-0.5' : isUltraCompact ? 'top-1 left-1' : 'top-1.5 left-1.5'
        } z-0 pointer-events-none`}
      >
        <span
          className={`${
            isNano ? 'w-1 h-1' : isUltraCompact ? 'w-1.5 h-1.5' : 'w-2 h-2'
          } rounded-full inline-block ${
            connectionState === 'connected'
              ? 'bg-emerald-500 shadow-[0_0_6px_rgba(16,185,129,0.9)]'
              : isOnline
              ? 'bg-amber-500'
              : 'bg-red-500'
          }`}
        />
      </div>

      {isNano && slotNumber !== undefined && (
        <div className="absolute top-0.5 right-0.5 z-0 pointer-events-none">
          <span className="text-[7px] font-mono text-zinc-500 bg-black/60 px-0.5 rounded">
            #{slotNumber}
          </span>
        </div>
      )}
    </div>
  );
}
