import { useState } from 'react';
import { useMutation } from '@tanstack/react-query';
import { X, TestTube, Loader2, CheckCircle, XCircle, Eye, EyeOff } from 'lucide-react';
import toast from 'react-hot-toast';
import { cameraApi } from '../services/api';
import type { Camera, CameraGroup, CreateCameraRequest, UpdateCameraRequest, TestConnectionResult } from '../types';

interface Props {
  camera: Camera | null;
  groups: CameraGroup[];
  onClose: () => void;
  onSuccess: () => void;
}

export default function CameraFormModal({ camera, groups, onClose, onSuccess }: Props) {
  const isEdit = !!camera;

  const [form, setForm] = useState({
    name: camera?.name ?? '',
    ip_address: camera?.ip_address ?? '',
    rtsp_port: camera?.rtsp_port ?? 554,
    rtsp_url: camera?.rtsp_url ?? '',
    username: camera?.username ?? '',
    password: '',
    group_id: camera?.group_id ?? '',
    transport_protocol: (camera?.transport_protocol ?? 'tcp') as 'tcp' | 'udp',
    main_stream_url: camera?.main_stream_url ?? '',
    sub_stream_url: camera?.sub_stream_url ?? '',
    location: camera?.location ?? '',
    description: camera?.description ?? '',
    enabled: camera?.enabled ?? true,
  });

  const [showPassword, setShowPassword] = useState(false);
  const [testResult, setTestResult] = useState<TestConnectionResult | null>(null);
  const [testing, setTesting] = useState(false);
  const [errors, setErrors] = useState<Record<string, string>>({});

  const validate = () => {
    const errs: Record<string, string> = {};
    if (!form.name.trim()) errs.name = 'Name is required';
    if (!form.ip_address.trim()) errs.ip_address = 'IP address is required';
    const trimmedUrl = form.rtsp_url.trim().toLowerCase();
    if (!form.rtsp_url.trim()) errs.rtsp_url = 'Stream URL is required';
    else if (
      !trimmedUrl.startsWith('rtsp://') &&
      !trimmedUrl.startsWith('rtsps://') &&
      !trimmedUrl.startsWith('http://') &&
      !trimmedUrl.startsWith('https://')
    ) {
      errs.rtsp_url = 'Must start with rtsp://, rtsps://, http://, or https:// (HLS)';
    }
    const portNum = Number(form.rtsp_port);
    if (!Number.isInteger(portNum) || portNum < 1 || portNum > 65535) errs.rtsp_port = 'Port must be 1-65535';
    setErrors(errs);
    return Object.keys(errs).length === 0;
  };

  const autoFillUrl = () => {
    if (form.ip_address && !form.rtsp_url) {
      const user = form.username ? `${form.username}:password@` : '';
      setForm((f) => ({
        ...f,
        rtsp_url: `rtsp://${user}${f.ip_address}:${f.rtsp_port}/stream1`,
      }));
    }
  };

  const handleTest = async () => {
    setTesting(true);
    setTestResult(null);
    try {
      let result: TestConnectionResult;
      if (isEdit && !form.password) {
        result = await cameraApi.test(camera!.id);
      } else {
        result = await cameraApi.testUrl({
          rtsp_url: form.rtsp_url,
          username: form.username || undefined,
          password: form.password || undefined,
          transport: form.transport_protocol,
          timeout: 10,
        });
      }
      setTestResult(result);
    } catch (err: any) {
      setTestResult({ success: false, latency_ms: null, error: err.message, stream_info: null });
    } finally {
      setTesting(false);
    }
  };

  const mutation = useMutation({
    mutationFn: async () => {
      const payload = {
        name: form.name.trim(),
        ip_address: form.ip_address.trim(),
        rtsp_port: Number(form.rtsp_port),
        rtsp_url: form.rtsp_url.trim(),
        username: form.username || undefined,
        password: form.password || undefined,
        group_id: form.group_id || undefined,
        transport_protocol: form.transport_protocol,
        main_stream_url: form.main_stream_url.trim() || undefined,
        sub_stream_url: form.sub_stream_url.trim() || undefined,
        location: form.location || undefined,
        description: form.description || undefined,
        enabled: form.enabled,
      };

      if (isEdit) {
        return cameraApi.update(camera!.id, payload as UpdateCameraRequest);
      } else {
        return cameraApi.create(payload as CreateCameraRequest);
      }
    },
    onSuccess: () => {
      toast.success(isEdit ? 'Camera updated' : 'Camera added');
      onSuccess();
    },
    onError: (err: Error) => toast.error(err.message),
  });

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (!validate()) return;
    mutation.mutate();
  };

  const set = (key: keyof typeof form) => (e: React.ChangeEvent<HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement>) => {
    const rawValue =
      e.target.type === 'checkbox'
        ? (e.target as HTMLInputElement).checked
        : key === 'rtsp_port'
        ? Number(e.target.value)
        : e.target.value;
    setForm((f) => ({ ...f, [key]: rawValue }));
    if (errors[key]) setErrors((prev) => { const n = { ...prev }; delete n[key]; return n; });
  };

  return (
    <div className="modal-overlay" onClick={(e) => e.target === e.currentTarget && onClose()}>
      <div className="modal-box max-w-2xl">
        <div className="modal-header">
          <h3 className="font-semibold text-surface-900">{isEdit ? 'Edit Camera' : 'Add New Camera'}</h3>
          <button className="btn-ghost btn-icon" onClick={onClose}><X size={18} /></button>
        </div>

        <form onSubmit={handleSubmit}>
          <div className="modal-body space-y-5">
            {/* Basic Info */}
            <div className="grid grid-cols-2 gap-4">
              <div className="form-group col-span-2">
                <label className="label">Camera Name *</label>
                <input className={`input ${errors.name ? 'border-red-500' : ''}`} placeholder="Front Entrance Camera" value={form.name} onChange={set('name')} />
                {errors.name && <p className="text-xs text-red-500">{errors.name}</p>}
              </div>

              <div className="form-group">
                <label className="label">IP Address *</label>
                <input className={`input font-mono ${errors.ip_address ? 'border-red-500' : ''}`} placeholder="192.168.1.100" value={form.ip_address} onChange={set('ip_address')} onBlur={autoFillUrl} />
                {errors.ip_address && <p className="text-xs text-red-500">{errors.ip_address}</p>}
              </div>

              <div className="form-group">
                <label className="label">RTSP Port</label>
                <input className={`input font-mono ${errors.rtsp_port ? 'border-red-500' : ''}`} type="number" min="1" max="65535" value={form.rtsp_port} onChange={set('rtsp_port')} />
                {errors.rtsp_port && <p className="text-xs text-red-500">{errors.rtsp_port}</p>}
              </div>
            </div>

            {/* RTSP URL */}
            <div className="form-group">
              <label className="label">Stream URL (RTSP / HLS .m3u8) *</label>
              <input className={`input font-mono text-xs ${errors.rtsp_url ? 'border-red-500' : ''}`} placeholder="rtsp://user:pass@192.168.1.100:554/stream1 or http://.../index.m3u8" value={form.rtsp_url} onChange={set('rtsp_url')} />
              {errors.rtsp_url && <p className="text-xs text-red-500">{errors.rtsp_url}</p>}
              <p className="text-xs text-surface-400 mt-1">Credentials in URL take precedence. Use the fields below as an alternative.</p>
            </div>

            {/* Auth */}
            <div className="grid grid-cols-2 gap-4">
              <div className="form-group">
                <label className="label">Username</label>
                <input className="input" placeholder="admin" value={form.username} onChange={set('username')} />
              </div>
              <div className="form-group">
                <label className="label">{isEdit ? 'New Password (leave blank to keep)' : 'Password'}</label>
                <div className="relative">
                  <input
                    className="input pr-10"
                    type={showPassword ? 'text' : 'password'}
                    placeholder={isEdit ? '••••••••' : 'password'}
                    value={form.password}
                    onChange={set('password')}
                  />
                  <button type="button" className="absolute right-3 top-1/2 -translate-y-1/2 text-surface-400" onClick={() => setShowPassword((v) => !v)}>
                    {showPassword ? <EyeOff size={15} /> : <Eye size={15} />}
                  </button>
                </div>
              </div>
            </div>

            {/* Config */}
            <div className="grid grid-cols-2 gap-4">
              <div className="form-group">
                <label className="label">Group</label>
                <select className="select" value={form.group_id} onChange={set('group_id')}>
                  <option value="">No Group</option>
                  {groups.map((g) => (
                    <option key={g.id} value={g.id}>{g.group_name}</option>
                  ))}
                </select>
              </div>
              <div className="form-group">
                <label className="label">Transport Protocol</label>
                <select className="select" value={form.transport_protocol} onChange={set('transport_protocol')}>
                  <option value="tcp">TCP (Recommended)</option>
                  <option value="udp">UDP</option>
                </select>
              </div>
            </div>

            {/* Sub/Main streams */}
            <div className="grid grid-cols-2 gap-4">
              <div className="form-group">
                <label className="label">Main Stream URL</label>
                <input className="input font-mono text-xs" placeholder="rtsp://...main" value={form.main_stream_url} onChange={set('main_stream_url')} />
              </div>
              <div className="form-group">
                <label className="label">Sub Stream URL</label>
                <input className="input font-mono text-xs" placeholder="rtsp://...sub" value={form.sub_stream_url} onChange={set('sub_stream_url')} />
              </div>
            </div>

            {/* Location/Description */}
            <div className="grid grid-cols-2 gap-4">
              <div className="form-group">
                <label className="label">Location</label>
                <input className="input" placeholder="Building A, Floor 2" value={form.location} onChange={set('location')} />
              </div>
              <div className="form-group flex items-center gap-3 pt-5">
                <input type="checkbox" id="enabled" className="w-4 h-4 accent-primary-500" checked={form.enabled} onChange={set('enabled')} />
                <label htmlFor="enabled" className="label mb-0 cursor-pointer">Enable camera</label>
              </div>
            </div>

            {/* Test Connection */}
            <div className="border border-surface-200 rounded-lg p-4 space-y-3">
              <div className="flex items-center justify-between">
                <span className="text-sm font-medium text-surface-700">Connection Test</span>
                <button
                  type="button"
                  className="btn-secondary btn-sm"
                  onClick={handleTest}
                  disabled={testing || !form.rtsp_url}
                >
                  {testing ? <Loader2 size={14} className="animate-spin" /> : <TestTube size={14} />}
                  Test Connection
                </button>
              </div>
              {testResult && (
                <div className={`flex items-start gap-3 p-3 rounded-lg text-sm ${
                  testResult.success ? 'bg-green-50 text-green-700' : 'bg-red-50 text-red-700'
                }`}>
                  {testResult.success ? <CheckCircle size={16} /> : <XCircle size={16} />}
                  <div>
                    {testResult.success ? (
                      <>
                        <p className="font-medium">Connection successful</p>
                        {testResult.latency_ms != null && <p className="text-xs opacity-80">Latency: {testResult.latency_ms}ms</p>}
                      </>
                    ) : (
                      <>
                        <p className="font-medium">Connection failed</p>
                        <p className="text-xs opacity-80">{testResult.error}</p>
                      </>
                    )}
                  </div>
                </div>
              )}
            </div>
          </div>

          <div className="modal-footer">
            <button type="button" className="btn-secondary" onClick={onClose}>Cancel</button>
            <button
              type="submit"
              className="btn-primary"
              disabled={mutation.isPending}
            >
              {mutation.isPending && <Loader2 size={14} className="animate-spin" />}
              {isEdit ? 'Save Changes' : 'Add Camera'}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
