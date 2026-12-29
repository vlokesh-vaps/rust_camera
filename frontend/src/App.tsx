import React from 'react';
import { BrowserRouter, Routes, Route, Navigate } from 'react-router-dom';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { Toaster } from 'react-hot-toast';
import Layout from './components/Layout';
import DashboardPage from './pages/DashboardPage';
import CamerasPage from './pages/CamerasPage';
import NvrsPage from './pages/NvrsPage';
import GroupsPage from './pages/GroupsPage';
import SettingsPage from './pages/SettingsPage';
import { useWebSocket } from './services/websocket';
import { useAppStore } from './hooks/useStore';
import type { WsMessage } from './types';

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 10_000,
      retry: 2,
      refetchOnWindowFocus: false,
    },
  },
});

interface ErrorBoundaryState {
  hasError: boolean;
  errorMessage: string;
}

class AppErrorBoundary extends React.Component<
  { children: React.ReactNode },
  ErrorBoundaryState
> {
  constructor(props: { children: React.ReactNode }) {
    super(props);
    this.state = { hasError: false, errorMessage: '' };
  }

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return {
      hasError: true,
      errorMessage: error?.message || 'Unexpected application error',
    };
  }

  componentDidCatch(error: Error) {
    console.error('[RTSP VMS] UI ErrorBoundary caught:', error);
  }

  render() {
    if (this.state.hasError) {
      return (
        <div className="min-h-screen bg-zinc-950 text-zinc-100 flex items-center justify-center p-6">
          <div className="max-w-lg w-full bg-zinc-900 border border-zinc-800 rounded-xl p-6 space-y-4 shadow-2xl">
            <h1 className="text-lg font-bold text-red-400">RTSP VMS UI Error</h1>
            <p className="text-sm text-zinc-300">{this.state.errorMessage}</p>
            <button
              type="button"
              onClick={() => window.location.reload()}
              className="px-4 py-2 rounded-lg bg-primary-600 hover:bg-primary-500 text-white text-sm font-medium"
            >
              Reload Application
            </button>
          </div>
        </div>
      );
    }
    return this.props.children;
  }
}

function WsListener() {
  const { updateCameraStatus, setStats, setResources, removeCamera } = useAppStore();

  useWebSocket((msg: WsMessage) => {
    switch (msg.type) {
      case 'CameraStatusUpdate':
        updateCameraStatus(
          msg.payload.camera_id,
          msg.payload.status,
          msg.payload.stream_status,
          msg.payload.error
        );
        break;
      case 'DashboardStats':
        setStats(msg.payload);
        break;
      case 'SystemResources':
        setResources(msg.payload);
        break;
      case 'CameraAdded':
        queryClient.invalidateQueries({ queryKey: ['cameras'] });
        queryClient.invalidateQueries({ queryKey: ['dashboard-stats'] });
        break;
      case 'CameraRemoved':
        removeCamera(msg.payload.camera_id);
        queryClient.invalidateQueries({ queryKey: ['cameras'] });
        queryClient.invalidateQueries({ queryKey: ['dashboard-stats'] });
        break;
      case 'NvrAdded':
      case 'NvrRemoved':
      case 'NvrStatusUpdate':
        queryClient.invalidateQueries({ queryKey: ['nvrs'] });
        queryClient.invalidateQueries({ queryKey: ['cameras'] });
        break;
      case 'ChannelStatusUpdate':
        queryClient.invalidateQueries({ queryKey: ['nvr-channels', msg.payload.nvr_id] });
        break;
    }
  });

  return null;
}

export default function App() {
  return (
    <AppErrorBoundary>
      <QueryClientProvider client={queryClient}>
        <BrowserRouter>
          <WsListener />
          <Toaster
            position="top-right"
            toastOptions={{
              duration: 4000,
              style: {
                borderRadius: '10px',
                fontSize: '14px',
              },
            }}
          />
          <Routes>
            <Route path="/" element={<Layout />}>
              <Route index element={<Navigate to="/dashboard" replace />} />
              <Route path="dashboard" element={<DashboardPage />} />
              <Route path="cameras" element={<CamerasPage />} />
              <Route path="nvrs" element={<NvrsPage />} />
              <Route path="groups" element={<GroupsPage />} />
              <Route path="live" element={null} />
              <Route path="settings" element={<SettingsPage />} />
            </Route>
          </Routes>
        </BrowserRouter>
      </QueryClientProvider>
    </AppErrorBoundary>
  );
}
