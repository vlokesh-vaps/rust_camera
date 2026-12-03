import { useEffect, useRef, useCallback } from 'react';
import type { WsMessage } from '../types';

type MessageHandler = (msg: WsMessage) => void;

let wsInstance: WebSocket | null = null;
let reconnectTimeout: ReturnType<typeof setTimeout> | null = null;
const handlers = new Set<MessageHandler>();
let reconnectDelay = 1000;

function connectWebSocket() {
  if (wsInstance && wsInstance.readyState === WebSocket.OPEN) return;

  const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  const wsUrl = `${protocol}//${window.location.host}/ws`;
  
  wsInstance = new WebSocket(wsUrl);

  wsInstance.onopen = () => {
    console.log('[WS] Connected');
    reconnectDelay = 1000; // reset backoff
  };

  wsInstance.onmessage = (event) => {
    try {
      const msg: WsMessage = JSON.parse(event.data);
      handlers.forEach((h) => h(msg));
    } catch {}
  };

  wsInstance.onclose = () => {
    console.log('[WS] Disconnected, reconnecting in', reconnectDelay, 'ms');
    wsInstance = null;
    reconnectTimeout = setTimeout(() => {
      reconnectDelay = Math.min(reconnectDelay * 2, 30000);
      connectWebSocket();
    }, reconnectDelay);
  };

  wsInstance.onerror = () => {
    wsInstance?.close();
  };
}

export function useWebSocket(onMessage: MessageHandler) {
  const handlerRef = useRef(onMessage);
  handlerRef.current = onMessage;

  const stableHandler = useCallback((msg: WsMessage) => {
    handlerRef.current(msg);
  }, []);

  useEffect(() => {
    handlers.add(stableHandler);
    connectWebSocket();

    return () => {
      handlers.delete(stableHandler);
    };
  }, [stableHandler]);
}

export function sendWsMessage(msg: unknown) {
  if (wsInstance?.readyState === WebSocket.OPEN) {
    wsInstance.send(JSON.stringify(msg));
  }
}
