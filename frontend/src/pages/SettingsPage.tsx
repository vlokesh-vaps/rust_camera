import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Settings, Database, Wifi, Shield, Server, RefreshCw, CheckCircle, XCircle } from 'lucide-react';
import { systemApi } from '../services/api';

export default function SettingsPage() {
  const [rtspDefaults, setRtspDefaults] = useState({
    defaultTransport: 'tcp',
    defaultTimeout: 10,
    reconnectEnabled: true,
    maxRetries: 10,
  });

  const { data: health, refetch: refetchHealth } = useQuery({
    queryKey: ['system-health'],
    queryFn: systemApi.health,
  });

  const { data: resources } = useQuery({
    queryKey: ['system-resources'],
    queryFn: systemApi.resources,
    refetchInterval: 10_000,
  });

  return (
    <div className="p-6 space-y-6 max-w-3xl">
      <div>
        <h2 className="text-2xl font-bold text-surface-900">Settings</h2>
        <p className="text-surface-500 text-sm">System and connection configuration</p>
      </div>

      {/* System Health */}
      <div className="card">
        <div className="card-header">
          <h3 className="font-semibold flex items-center gap-2"><Server size={16} />System Health</h3>
          <button className="btn-secondary btn-sm" onClick={() => refetchHealth()}>
            <RefreshCw size={13} /> Refresh
          </button>
        </div>
        <div className="card-body space-y-3">
          {health ? (
            <div className="grid grid-cols-2 gap-4">
              <div className="flex items-center gap-3 p-3 bg-surface-50 rounded-lg">
                {health.status === 'healthy' ? (
                  <CheckCircle size={20} className="text-green-500" />
                ) : (
                  <XCircle size={20} className="text-red-500" />
                )}
                <div>
                  <p className="text-sm font-medium">System Status</p>
                  <p className={`text-xs ${health.status === 'healthy' ? 'text-green-600' : 'text-red-600'}`}>
                    {health.status.toUpperCase()}
                  </p>
                </div>
              </div>
              <div className="flex items-center gap-3 p-3 bg-surface-50 rounded-lg">
                <Database size={20} className={health.database_ok ? 'text-green-500' : 'text-red-500'} />
                <div>
                  <p className="text-sm font-medium">Database</p>
                  <p className={`text-xs ${health.database_ok ? 'text-green-600' : 'text-red-600'}`}>
                    {health.database_ok ? 'Connected' : 'Error'}
                  </p>
                </div>
              </div>
              <div className="flex items-center gap-3 p-3 bg-surface-50 rounded-lg">
                <Server size={20} className="text-primary-500" />
                <div>
                  <p className="text-sm font-medium">Version</p>
                  <p className="text-xs text-surface-500">v{health.version}</p>
                </div>
              </div>
              <div className="flex items-center gap-3 p-3 bg-surface-50 rounded-lg">
                <RefreshCw size={20} className="text-blue-500" />
                <div>
                  <p className="text-sm font-medium">Uptime</p>
                  <p className="text-xs text-surface-500">
                    {Math.floor(health.uptime_seconds / 3600)}h {Math.floor((health.uptime_seconds % 3600) / 60)}m
                  </p>
                </div>
              </div>
            </div>
          ) : (
            <p className="text-surface-400 text-sm">Loading...</p>
          )}
        </div>
      </div>

      {/* RTSP Connection Defaults */}
      <div className="card">
        <div className="card-header">
          <h3 className="font-semibold flex items-center gap-2"><Wifi size={16} />RTSP Connection Defaults</h3>
        </div>
        <div className="card-body space-y-4">
          <div className="grid grid-cols-2 gap-4">
            <div className="form-group">
              <label className="label">Default Transport</label>
              <select
                className="select"
                value={rtspDefaults.defaultTransport}
                onChange={(e) => setRtspDefaults((p) => ({ ...p, defaultTransport: e.target.value }))}
              >
                <option value="tcp">TCP (Recommended)</option>
                <option value="udp">UDP</option>
              </select>
            </div>
            <div className="form-group">
              <label className="label">Connection Timeout (seconds)</label>
              <input
                type="number"
                className="input"
                min="1"
                max="60"
                value={rtspDefaults.defaultTimeout}
                onChange={(e) => setRtspDefaults((p) => ({ ...p, defaultTimeout: Number(e.target.value) }))}
              />
            </div>
            <div className="form-group">
              <label className="label">Max Reconnect Attempts</label>
              <input
                type="number"
                className="input"
                min="0"
                max="100"
                value={rtspDefaults.maxRetries}
                onChange={(e) => setRtspDefaults((p) => ({ ...p, maxRetries: Number(e.target.value) }))}
              />
            </div>
            <div className="form-group flex items-center gap-3 pt-5">
              <input
                type="checkbox"
                id="reconnect"
                className="w-4 h-4 accent-primary-500"
                checked={rtspDefaults.reconnectEnabled}
                onChange={(e) => setRtspDefaults((p) => ({ ...p, reconnectEnabled: e.target.checked }))}
              />
              <label htmlFor="reconnect" className="label mb-0 cursor-pointer">Auto-reconnect cameras</label>
            </div>
          </div>
          <div className="pt-2">
            <p className="text-xs text-surface-400">
              Note: Per-camera settings override these defaults. Changes apply to new cameras only.
            </p>
          </div>
        </div>
      </div>

      {/* Security */}
      <div className="card">
        <div className="card-header">
          <h3 className="font-semibold flex items-center gap-2"><Shield size={16} />Security</h3>
        </div>
        <div className="card-body space-y-3">
          <div className="p-3 bg-green-50 border border-green-200 rounded-lg text-sm text-green-800">
            <p className="font-medium mb-1">✓ Credentials are encrypted at rest</p>
            <p className="text-xs text-green-700">Camera passwords are encrypted using AES-256-GCM. Credentials are never returned in API responses.</p>
          </div>
          <div className="p-3 bg-blue-50 border border-blue-200 rounded-lg text-sm text-blue-800">
            <p className="font-medium mb-1">ℹ RTSP streams stay server-side</p>
            <p className="text-xs text-blue-700">RTSP connections are managed by the backend. Only WebRTC streams are sent to the browser — camera credentials are never exposed to the frontend.</p>
          </div>
        </div>
      </div>

      {/* Resources */}
      {resources && (
        <div className="card">
          <div className="card-header">
            <h3 className="font-semibold">Resource Usage</h3>
          </div>
          <div className="card-body">
            <div className="grid grid-cols-3 gap-4 text-center">
              <div className="p-3 bg-surface-50 rounded-lg">
                <p className="text-2xl font-bold text-primary-600">{resources.cpu_usage_percent.toFixed(0)}%</p>
                <p className="text-xs text-surface-500 mt-1">CPU Usage</p>
              </div>
              <div className="p-3 bg-surface-50 rounded-lg">
                <p className="text-2xl font-bold text-blue-600">{resources.memory_used_mb}MB</p>
                <p className="text-xs text-surface-500 mt-1">Memory Used</p>
              </div>
              <div className="p-3 bg-surface-50 rounded-lg">
                <p className="text-2xl font-bold text-green-600">{resources.active_streams}</p>
                <p className="text-xs text-surface-500 mt-1">Active Streams</p>
              </div>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
