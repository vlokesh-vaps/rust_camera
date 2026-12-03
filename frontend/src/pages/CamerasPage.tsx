import { useState, useEffect } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { 
  Plus, Search, Camera, Edit2, Trash2, Wifi, WifiOff, Play, 
  Square, TestTube, Loader2, ChevronDown, Filter, AlertCircle,
  FileSpreadsheet
} from 'lucide-react';
import toast from 'react-hot-toast';
import { cameraApi, groupApi } from '../services/api';
import { useAppStore } from '../hooks/useStore';
import StatusBadge from '../components/StatusBadge';
import CameraFormModal from '../components/CameraFormModal';
import CameraImportModal from '../components/CameraImportModal';
import type { Camera as CameraType } from '../types';

export default function CamerasPage() {
  const queryClient = useQueryClient();
  const { cameras, setCameras, searchQuery, setSearchQuery, selectedGroupId, setSelectedGroupId } = useAppStore();
  const [showForm, setShowForm] = useState(false);
  const [showImport, setShowImport] = useState(false);
  const [editCamera, setEditCamera] = useState<CameraType | null>(null);
  const [testingId, setTestingId] = useState<string | null>(null);
  const [connectingId, setConnectingId] = useState<string | null>(null);

  const { data: fetchedCameras, isLoading } = useQuery({
    queryKey: ['cameras'],
    queryFn: cameraApi.list,
    refetchInterval: 15_000,
  });

  const { data: groups = [] } = useQuery({
    queryKey: ['groups'],
    queryFn: groupApi.list,
  });

  useEffect(() => {
    if (fetchedCameras) setCameras(fetchedCameras);
  }, [fetchedCameras, setCameras]);

  const deleteMutation = useMutation({
    mutationFn: cameraApi.delete,
    onSuccess: (_, id) => {
      queryClient.invalidateQueries({ queryKey: ['cameras'] });
      toast.success('Camera removed');
    },
    onError: (err: Error) => toast.error(err.message),
  });

  const connectMutation = useMutation({
    mutationFn: cameraApi.connect,
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['cameras'] });
      toast.success('Camera connecting...');
    },
    onError: (err: Error) => toast.error(err.message),
    onSettled: () => setConnectingId(null),
  });

  const disconnectMutation = useMutation({
    mutationFn: cameraApi.disconnect,
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['cameras'] });
      toast.success('Camera disconnected');
    },
    onError: (err: Error) => toast.error(err.message),
  });

  const handleTest = async (cam: CameraType) => {
    setTestingId(cam.id);
    try {
      const result = await cameraApi.test(cam.id);
      if (result.success) {
        toast.success(`Connected! Latency: ${result.latency_ms}ms`);
      } else {
        toast.error(`Test failed: ${result.error}`);
      }
    } catch (err: any) {
      toast.error(err.message);
    } finally {
      setTestingId(null);
    }
  };

  const handleDelete = (cam: CameraType) => {
    if (confirm(`Delete camera "${cam.name}"? This will stop its stream.`)) {
      deleteMutation.mutate(cam.id);
    }
  };

  // Filter cameras
  const filtered = (cameras.length > 0 ? cameras : fetchedCameras ?? []).filter((cam) => {
    const matchSearch =
      !searchQuery ||
      cam.name.toLowerCase().includes(searchQuery.toLowerCase()) ||
      cam.ip_address.includes(searchQuery) ||
      cam.rtsp_url.toLowerCase().includes(searchQuery.toLowerCase());
    const matchGroup = !selectedGroupId || cam.group_id === selectedGroupId;
    return matchSearch && matchGroup;
  });

  return (
    <div className="p-6 space-y-5">
      {/* Header */}
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-2xl font-bold text-surface-900">Cameras</h2>
          <p className="text-surface-500 text-sm mt-0.5">
            {filtered.length} of {cameras.length || fetchedCameras?.length || 0} cameras
          </p>
        </div>
        <div className="flex items-center gap-2">
          <button
            className="btn-secondary flex items-center gap-1.5"
            onClick={() => setShowImport(true)}
            title="Import cameras from Excel or CSV file"
          >
            <FileSpreadsheet size={16} />
            <span>Import List</span>
          </button>
          <button className="btn-primary" onClick={() => { setEditCamera(null); setShowForm(true); }}>
            <Plus size={16} />
            Add Camera
          </button>
        </div>
      </div>

      {/* Filters */}
      <div className="flex gap-3 items-center flex-wrap">
        <div className="relative flex-1 min-w-48 max-w-sm">
          <Search size={15} className="absolute left-3 top-1/2 -translate-y-1/2 text-surface-400" />
          <input
            className="input pl-9"
            placeholder="Search cameras..."
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
          />
        </div>
        <select
          className="select w-44"
          value={selectedGroupId ?? ''}
          onChange={(e) => setSelectedGroupId(e.target.value || null)}
        >
          <option value="">All Groups</option>
          {groups.map((g) => (
            <option key={g.id} value={g.id}>{g.group_name}</option>
          ))}
        </select>
      </div>

      {/* Camera table */}
      <div className="card overflow-hidden">
        {isLoading ? (
          <div className="flex items-center justify-center h-48">
            <Loader2 className="animate-spin text-primary-500" size={28} />
          </div>
        ) : filtered.length === 0 ? (
          <div className="flex flex-col items-center justify-center h-48 text-surface-400 gap-3">
            <Camera size={40} strokeWidth={1} />
            <p className="text-sm">No cameras found</p>
            <button className="btn-primary btn-sm" onClick={() => setShowForm(true)}>
              Add your first camera
            </button>
          </div>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full">
              <thead className="bg-surface-50 sticky top-0 z-10 border-b border-surface-200 shadow-sm">
                <tr>
                  <th className="table-header text-left">Camera</th>
                  <th className="table-header text-left">IP / Port</th>
                  <th className="table-header text-left">Group</th>
                  <th className="table-header text-left">Status</th>
                  <th className="table-header text-left">Stream</th>
                  <th className="table-header text-left">Last Connected</th>
                  <th className="table-header text-right">Actions</th>
                </tr>
              </thead>
              <tbody>
                {filtered.map((cam) => {
                  const isConnected = cam.status?.connection_status === 'connected';
                  const isStreaming = cam.status?.stream_status === 'streaming';

                  return (
                    <tr key={cam.id} className="table-row">
                      <td className="table-cell">
                        <div className="flex items-center gap-3">
                          <div className={`w-8 h-8 rounded-lg flex items-center justify-center ${
                            isConnected ? 'bg-green-100' : 'bg-surface-100'
                          }`}>
                            <Camera size={15} className={isConnected ? 'text-green-600' : 'text-surface-400'} />
                          </div>
                          <div>
                            <p className="font-medium text-surface-900">{cam.name}</p>
                            {cam.location && (
                              <p className="text-xs text-surface-400">{cam.location}</p>
                            )}
                          </div>
                        </div>
                      </td>
                      <td className="table-cell font-mono text-xs">
                        {cam.ip_address}:{cam.rtsp_port}
                      </td>
                      <td className="table-cell">
                        {cam.group_name ? (
                          <span className="badge bg-primary-100 text-primary-700">
                            {cam.group_name}
                          </span>
                        ) : (
                          <span className="text-surface-400 text-xs">—</span>
                        )}
                      </td>
                      <td className="table-cell">
                        <StatusBadge status={cam.status?.connection_status ?? 'disconnected'} />
                        {cam.status?.last_error && (
                          <p className="text-xs text-red-500 mt-0.5 max-w-32 truncate" title={cam.status.last_error}>
                            {cam.status.last_error}
                          </p>
                        )}
                      </td>
                      <td className="table-cell">
                        <span className={`text-xs font-medium ${isStreaming ? 'text-green-600' : 'text-surface-400'}`}>
                          {cam.status?.stream_status ?? 'stopped'}
                        </span>
                      </td>
                      <td className="table-cell text-xs text-surface-500">
                        {cam.status?.last_connected_at
                          ? new Date(cam.status.last_connected_at).toLocaleString()
                          : '—'}
                      </td>
                      <td className="table-cell">
                        <div className="flex items-center justify-end gap-1">
                          {/* Test */}
                          <button
                            className="btn-ghost btn-icon btn-sm"
                            title="Test connection"
                            onClick={() => handleTest(cam)}
                            disabled={testingId === cam.id}
                          >
                            {testingId === cam.id ? (
                              <Loader2 size={14} className="animate-spin" />
                            ) : (
                              <TestTube size={14} />
                            )}
                          </button>

                          {/* Connect/Disconnect */}
                          {isConnected ? (
                            <button
                              className="btn-ghost btn-icon btn-sm"
                              title="Disconnect"
                              onClick={() => disconnectMutation.mutate(cam.id)}
                            >
                              <Square size={14} />
                            </button>
                          ) : (
                            <button
                              className="btn-ghost btn-icon btn-sm text-green-600"
                              title="Connect"
                              onClick={() => { setConnectingId(cam.id); connectMutation.mutate(cam.id); }}
                              disabled={connectingId === cam.id}
                            >
                              {connectingId === cam.id ? (
                                <Loader2 size={14} className="animate-spin" />
                              ) : (
                                <Play size={14} />
                              )}
                            </button>
                          )}

                          {/* Edit */}
                          <button
                            className="btn-ghost btn-icon btn-sm"
                            title="Edit"
                            onClick={() => { setEditCamera(cam); setShowForm(true); }}
                          >
                            <Edit2 size={14} />
                          </button>

                          {/* Delete */}
                          <button
                            className="btn-ghost btn-icon btn-sm text-red-500"
                            title="Delete"
                            onClick={() => handleDelete(cam)}
                          >
                            <Trash2 size={14} />
                          </button>
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </div>

      {/* Camera Form Modal */}
      {showForm && (
        <CameraFormModal
          camera={editCamera}
          groups={groups}
          onClose={() => { setShowForm(false); setEditCamera(null); }}
          onSuccess={() => {
            setShowForm(false);
            setEditCamera(null);
            queryClient.invalidateQueries({ queryKey: ['cameras'] });
          }}
        />
      )}

      {/* Camera Bulk Import Modal */}
      {showImport && (
        <CameraImportModal
          onClose={() => setShowImport(false)}
          onSuccess={() => {
            queryClient.invalidateQueries({ queryKey: ['cameras'] });
            queryClient.invalidateQueries({ queryKey: ['groups'] });
          }}
        />
      )}
    </div>
  );
}
