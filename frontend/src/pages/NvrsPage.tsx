import { useState, useMemo } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import toast from 'react-hot-toast';
import {
  Server,
  Plus,
  Trash2,
  Edit2,
  Play,
  Square,
  Wifi,
  RefreshCw,
  CheckCircle2,
  XCircle,
  AlertTriangle,
  ChevronDown,
  ChevronRight,
  Layers,
  Shield,
} from 'lucide-react';
import { nvrApi, channelApi } from '../services/api';
import type {
  CreateNvrRequest,
  NvrChannel,
  NvrDevice,
  NvrProfile,
  NvrTestResult,
  NvrVendor,
} from '../types';

const VENDOR_OPTIONS: { value: NvrVendor; label: string; badge: string }[] = [
  { value: 'panasonic', label: 'Panasonic', badge: 'bg-blue-500/15 text-blue-400 border-blue-500/30' },
  { value: 'hikvision', label: 'Hikvision', badge: 'bg-red-500/15 text-red-400 border-red-500/30' },
  { value: 'cpplus', label: 'CP PLUS', badge: 'bg-amber-500/15 text-amber-400 border-amber-500/30' },
  { value: 'hls', label: 'HLS Camera (.m3u8)', badge: 'bg-emerald-500/15 text-emerald-400 border-emerald-500/30' },
  { value: 'generic_rtsp', label: 'Generic RTSP', badge: 'bg-zinc-500/15 text-zinc-300 border-zinc-500/30' },
];

function vendorBadge(vendor: string) {
  return VENDOR_OPTIONS.find((v) => v.value === vendor) ?? VENDOR_OPTIONS[4];
}

export default function NvrsPage() {
  const queryClient = useQueryClient();
  const [showForm, setShowForm] = useState(false);
  const [editingNvr, setEditingNvr] = useState<NvrDevice | null>(null);
  const [expandedNvrId, setExpandedNvrId] = useState<string | null>(null);
  const [editingChannel, setEditingChannel] = useState<NvrChannel | null>(null);
  const [testResult, setTestResult] = useState<NvrTestResult | null>(null);

  // Form state
  const [vendor, setVendor] = useState<NvrVendor>('hikvision');
  const [model, setModel] = useState('');
  const [name, setName] = useState('');
  const [ipAddress, setIpAddress] = useState('');
  const [rtspPort, setRtspPort] = useState(554);
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [channelCount, setChannelCount] = useState(8);
  const [channelStartIndex, setChannelStartIndex] = useState(1);
  const [mainTemplate, setMainTemplate] = useState('');
  const [subTemplate, setSubTemplate] = useState('');
  const [transport, setTransport] = useState<'tcp' | 'udp'>('tcp');

  // Channel edit state
  const [chName, setChName] = useState('');
  const [chMainUrl, setChMainUrl] = useState('');
  const [chSubUrl, setChSubUrl] = useState('');

  const { data: profiles = [] } = useQuery({
    queryKey: ['nvr-profiles'],
    queryFn: nvrApi.listProfiles,
  });

  const { data: nvrs = [], isLoading } = useQuery({
    queryKey: ['nvrs'],
    queryFn: nvrApi.list,
    refetchInterval: 10000,
  });

  const { data: duplicates = [] } = useQuery({
    queryKey: ['channel-duplicates'],
    queryFn: channelApi.findDuplicates,
    refetchInterval: 15000,
  });

  const { data: expandedChannels = [], refetch: refetchChannels } = useQuery({
    queryKey: ['nvr-channels', expandedNvrId],
    queryFn: () => (expandedNvrId ? nvrApi.listChannels(expandedNvrId) : Promise.resolve([])),
    enabled: Boolean(expandedNvrId),
  });

  const vendorProfiles = useMemo(
    () => profiles.filter((p) => p.vendor === vendor),
    [profiles, vendor]
  );

  const applyProfileDefaults = (selectedVendor: NvrVendor, selectedModel?: string) => {
    const matches = profiles.filter((p) => p.vendor === selectedVendor);
    const chosen: NvrProfile | undefined =
      (selectedModel && matches.find((p) => p.model === selectedModel)) || matches[0];
    if (chosen) {
      setModel(chosen.model);
      setRtspPort(chosen.default_port);
      setChannelStartIndex(chosen.channel_start_index);
      setMainTemplate(chosen.main_url_template);
      setSubTemplate(chosen.sub_url_template ?? '');
    }
  };

  const resetForm = () => {
    setEditingNvr(null);
    setVendor('hikvision');
    setName('');
    setIpAddress('');
    setUsername('');
    setPassword('');
    setChannelCount(8);
    setTransport('tcp');
    setTestResult(null);
    applyProfileDefaults('hikvision');
  };

  const openCreateModal = () => {
    resetForm();
    setShowForm(true);
  };

  const openEditModal = (nvr: NvrDevice) => {
    setEditingNvr(nvr);
    setVendor(nvr.vendor);
    setModel(nvr.model ?? '');
    setName(nvr.name);
    setIpAddress(nvr.ip_address);
    setRtspPort(nvr.rtsp_port);
    setUsername(nvr.username ?? '');
    setPassword('');
    setChannelCount(nvr.channel_count);
    setChannelStartIndex(nvr.channel_start_index);
    setMainTemplate(nvr.main_url_template ?? '');
    setSubTemplate(nvr.sub_url_template ?? '');
    setTransport(nvr.transport_protocol);
    setTestResult(null);
    setShowForm(true);
  };

  const testConfigMutation = useMutation({
    mutationFn: () =>
      nvrApi.testConfig({
        vendor,
        model: model || undefined,
        ip_address: ipAddress,
        rtsp_port: rtspPort,
        username: username || undefined,
        password: password || undefined,
        channel_number: channelStartIndex,
        channel_start_index: channelStartIndex,
        main_url_template: mainTemplate || undefined,
        sub_url_template: subTemplate || undefined,
        transport_protocol: transport,
      }),
    onSuccess: (res) => {
      setTestResult(res);
      if (res.success) {
        toast.success(`NVR reachable (${res.latency_ms ?? 0}ms)`);
      } else {
        toast.error(res.error || 'NVR connectivity test failed');
      }
    },
    onError: (err: Error) => toast.error(err.message),
  });

  const saveNvrMutation = useMutation({
    mutationFn: async () => {
      const payload: CreateNvrRequest = {
        vendor,
        model: model || undefined,
        name,
        ip_address: ipAddress,
        rtsp_port: rtspPort,
        username: username || undefined,
        password: password || undefined,
        channel_count: channelCount,
        channel_start_index: channelStartIndex,
        main_url_template: mainTemplate || undefined,
        sub_url_template: subTemplate || undefined,
        transport_protocol: transport,
        auto_create_channels: true,
      };
      if (editingNvr) {
        return nvrApi.update(editingNvr.id, payload);
      }
      return nvrApi.create(payload);
    },
    onSuccess: (saved) => {
      toast.success(editingNvr ? 'NVR updated' : 'NVR registered and channels generated');
      setShowForm(false);
      setExpandedNvrId(saved.id);
      queryClient.invalidateQueries({ queryKey: ['nvrs'] });
      queryClient.invalidateQueries({ queryKey: ['cameras'] });
      queryClient.invalidateQueries({ queryKey: ['nvr-channels', saved.id] });
    },
    onError: (err: Error) => toast.error(err.message),
  });

  const deleteNvrMutation = useMutation({
    mutationFn: (id: string) => nvrApi.delete(id),
    onSuccess: () => {
      toast.success('NVR removed');
      queryClient.invalidateQueries({ queryKey: ['nvrs'] });
      queryClient.invalidateQueries({ queryKey: ['cameras'] });
      queryClient.invalidateQueries({ queryKey: ['channel-duplicates'] });
    },
    onError: (err: Error) => toast.error(err.message),
  });

  const testSavedNvrMutation = useMutation({
    mutationFn: (id: string) => nvrApi.test(id),
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ['nvrs'] });
      if (res.success) {
        toast.success(`NVR online (${res.latency_ms ?? 0}ms)`);
      } else {
        toast.error(res.error || 'NVR unreachable');
      }
    },
    onError: (err: Error) => toast.error(err.message),
  });

  const discoverMutation = useMutation({
    mutationFn: (nvr: NvrDevice) =>
      nvrApi.discoverChannels(nvr.id, {
        channel_count: nvr.channel_count,
        channel_start_index: nvr.channel_start_index,
      }),
    onSuccess: (_, nvr) => {
      toast.success('Channels synced to unified VMS');
      setExpandedNvrId(nvr.id);
      queryClient.invalidateQueries({ queryKey: ['nvr-channels', nvr.id] });
      queryClient.invalidateQueries({ queryKey: ['cameras'] });
      queryClient.invalidateQueries({ queryKey: ['nvrs'] });
    },
    onError: (err: Error) => toast.error(err.message),
  });

  const saveChannelEditMutation = useMutation({
    mutationFn: () => {
      if (!editingChannel) throw new Error('No channel selected');
      return channelApi.update(editingChannel.id, {
        camera_name: chName,
        main_stream_url: chMainUrl,
        sub_stream_url: chSubUrl || undefined,
      });
    },
    onSuccess: () => {
      toast.success('Channel updated');
      setEditingChannel(null);
      refetchChannels();
      queryClient.invalidateQueries({ queryKey: ['cameras'] });
      queryClient.invalidateQueries({ queryKey: ['channel-duplicates'] });
    },
    onError: (err: Error) => toast.error(err.message),
  });

  return (
    <div className="p-6 space-y-6 max-w-7xl mx-auto">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-2xl font-bold text-zinc-100 flex items-center gap-2.5">
            <Server className="text-primary-400" size={24} />
            Multi-Vendor NVR Management
          </h1>
          <p className="text-sm text-zinc-400 mt-1">
            Register Panasonic, Hikvision, and CP PLUS NVRs into the unified RTSP &amp; MediaMTX engine.
          </p>
        </div>

        <button
          type="button"
          onClick={openCreateModal}
          className="flex items-center gap-2 px-4 py-2 rounded-lg bg-primary-600 hover:bg-primary-500 text-white text-sm font-medium transition-colors shadow-lg shadow-primary-600/20"
        >
          <Plus size={16} />
          Add NVR
        </button>
      </div>

      {/* Duplicate Stream Warning */}
      {duplicates.length > 0 && (
        <div className="bg-amber-500/10 border border-amber-500/30 rounded-xl p-4 flex items-start gap-3">
          <AlertTriangle className="text-amber-400 flex-shrink-0 mt-0.5" size={18} />
          <div className="text-sm">
            <div className="font-semibold text-amber-300">
              Duplicate RTSP Stream Sources Detected ({duplicates.length})
            </div>
            <p className="text-zinc-300 mt-1">
              {duplicates.map((d) => `${d.normalized_url} (${d.count} channels)`).join(' · ')}
            </p>
          </div>
        </div>
      )}

      {/* NVR List */}
      {isLoading ? (
        <div className="text-zinc-400 text-sm py-12 text-center">Loading registered NVRs...</div>
      ) : nvrs.length === 0 ? (
        <div className="bg-zinc-900/70 border border-zinc-800 rounded-xl p-10 text-center space-y-3">
          <Server size={36} className="mx-auto text-zinc-600" />
          <h2 className="text-lg font-semibold text-zinc-200">No NVRs Registered</h2>
          <p className="text-sm text-zinc-400 max-w-md mx-auto">
            Add a Panasonic, Hikvision, or CP PLUS NVR to automatically map its channels into the unified Live Matrix.
          </p>
          <button
            type="button"
            onClick={openCreateModal}
            className="inline-flex items-center gap-2 px-4 py-2 rounded-lg bg-primary-600 hover:bg-primary-500 text-white text-sm font-medium"
          >
            <Plus size={16} /> Register First NVR
          </button>
        </div>
      ) : (
        <div className="space-y-3">
          {nvrs.map((nvr) => {
            const badge = vendorBadge(nvr.vendor);
            const isExpanded = expandedNvrId === nvr.id;

            return (
              <div
                key={nvr.id}
                className="bg-zinc-900/80 border border-zinc-800 rounded-xl overflow-hidden"
              >
                <div className="p-4 flex flex-wrap items-center justify-between gap-4">
                  <div className="flex items-center gap-3 min-w-0">
                    <button
                      type="button"
                      onClick={() => setExpandedNvrId(isExpanded ? null : nvr.id)}
                      className="p-1.5 rounded-lg hover:bg-zinc-800 text-zinc-400 hover:text-zinc-100"
                      title="Toggle channels"
                    >
                      {isExpanded ? <ChevronDown size={18} /> : <ChevronRight size={18} />}
                    </button>

                    <div className="min-w-0">
                      <div className="flex items-center gap-2 flex-wrap">
                        <span className="font-semibold text-zinc-100">{nvr.name}</span>
                        <span className={`text-[11px] font-medium px-2 py-0.5 rounded-full border ${badge.badge}`}>
                          {badge.label}
                        </span>
                        {nvr.model && (
                          <span className="text-xs text-zinc-400 font-mono">{nvr.model}</span>
                        )}
                        <span
                          className={`text-[11px] px-2 py-0.5 rounded-full ${
                            nvr.connection_status === 'connected'
                              ? 'bg-emerald-500/15 text-emerald-400'
                              : nvr.connection_status === 'failed'
                              ? 'bg-red-500/15 text-red-400'
                              : 'bg-zinc-800 text-zinc-400'
                          }`}
                        >
                          {nvr.connection_status}
                        </span>
                      </div>
                      <div className="text-xs text-zinc-400 mt-1 flex items-center gap-3 flex-wrap">
                        <span className="font-mono">
                          {nvr.ip_address}:{nvr.rtsp_port} ({nvr.transport_protocol.toUpperCase()})
                        </span>
                        <span>
                          {nvr.active_channels} / {nvr.channel_count} channels active
                        </span>
                        {nvr.has_password && (
                          <span className="inline-flex items-center gap-1 text-emerald-400/90">
                            <Shield size={11} /> Encrypted credentials
                          </span>
                        )}
                      </div>
                    </div>
                  </div>

                  <div className="flex items-center gap-2">
                    <button
                      type="button"
                      onClick={() => testSavedNvrMutation.mutate(nvr.id)}
                      className="px-2.5 py-1.5 rounded-lg bg-zinc-800 hover:bg-zinc-700 text-zinc-200 text-xs flex items-center gap-1.5"
                    >
                      <Wifi size={13} /> Test
                    </button>
                    <button
                      type="button"
                      onClick={() => discoverMutation.mutate(nvr)}
                      className="px-2.5 py-1.5 rounded-lg bg-zinc-800 hover:bg-zinc-700 text-zinc-200 text-xs flex items-center gap-1.5"
                    >
                      <RefreshCw size={13} /> Sync Channels
                    </button>
                    <button
                      type="button"
                      onClick={() => openEditModal(nvr)}
                      className="p-1.5 rounded-lg bg-zinc-800 hover:bg-zinc-700 text-zinc-300"
                      title="Edit NVR"
                    >
                      <Edit2 size={14} />
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        if (window.confirm(`Delete NVR "${nvr.name}" and all its channels?`)) {
                          deleteNvrMutation.mutate(nvr.id);
                        }
                      }}
                      className="p-1.5 rounded-lg bg-red-500/10 hover:bg-red-500/20 text-red-400"
                      title="Delete NVR"
                    >
                      <Trash2 size={14} />
                    </button>
                  </div>
                </div>

                {/* Expanded Channels Table */}
                {isExpanded && (
                  <div className="border-t border-zinc-800 bg-zinc-950/60 p-4">
                    <div className="flex items-center justify-between mb-3">
                      <h3 className="text-xs font-semibold uppercase tracking-wider text-zinc-400 flex items-center gap-1.5">
                        <Layers size={14} /> NVR Channels ({expandedChannels.length})
                      </h3>
                    </div>

                    {expandedChannels.length === 0 ? (
                      <div className="text-xs text-zinc-500 py-4">
                        No channels configured yet. Click "Sync Channels" to generate channels from the vendor profile.
                      </div>
                    ) : (
                      <div className="overflow-x-auto">
                        <table className="w-full text-xs text-left">
                          <thead className="text-zinc-400 border-b border-zinc-800">
                            <tr>
                              <th className="py-2 pr-3">CH</th>
                              <th className="py-2 pr-3">Camera Name</th>
                              <th className="py-2 pr-3">Main Stream URL</th>
                              <th className="py-2 pr-3">Substream URL</th>
                              <th className="py-2 pr-3">Status</th>
                              <th className="py-2 text-right">Actions</th>
                            </tr>
                          </thead>
                          <tbody className="divide-y divide-zinc-800/70">
                            {expandedChannels.map((ch) => (
                              <tr key={ch.id} className="hover:bg-zinc-900/50">
                                <td className="py-2 pr-3 font-mono text-zinc-300">
                                  CH{String(ch.channel_number).padStart(2, '0')}
                                </td>
                                <td className="py-2 pr-3 font-medium text-zinc-200">{ch.camera_name}</td>
                                <td className="py-2 pr-3 font-mono text-zinc-400 max-w-xs truncate" title={ch.main_stream_url}>
                                  {ch.main_stream_url}
                                </td>
                                <td className="py-2 pr-3 font-mono text-zinc-500 max-w-xs truncate" title={ch.sub_stream_url ?? ''}>
                                  {ch.sub_stream_url || '—'}
                                </td>
                                <td className="py-2 pr-3">
                                  <span
                                    className={`px-2 py-0.5 rounded-full text-[11px] ${
                                      ch.connection_status === 'connected'
                                        ? 'bg-emerald-500/15 text-emerald-400'
                                        : ch.connection_status === 'connecting' || ch.connection_status === 'reconnecting'
                                        ? 'bg-amber-500/15 text-amber-400'
                                        : 'bg-zinc-800 text-zinc-400'
                                    }`}
                                  >
                                    {ch.connection_status}
                                  </span>
                                </td>
                                <td className="py-2 text-right space-x-1 whitespace-nowrap">
                                  <button
                                    type="button"
                                    onClick={async () => {
                                      try {
                                        const res = await channelApi.test(ch.id);
                                        if (res.success) toast.success(`CH${ch.channel_number} OK (${res.latency_ms ?? 0}ms)`);
                                        else toast.error(res.error || 'Test failed');
                                      } catch (err: any) {
                                        toast.error(err?.message || 'Channel test failed');
                                      }
                                    }}
                                    className="px-2 py-1 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-300"
                                  >
                                    Test
                                  </button>
                                  <button
                                    type="button"
                                    onClick={async () => {
                                      try {
                                        await channelApi.connect(ch.id);
                                        toast.success(`Connecting CH${ch.channel_number}`);
                                        refetchChannels();
                                      } catch (err: any) {
                                        toast.error(err?.message || 'Failed to connect channel');
                                      }
                                    }}
                                    className="p-1 rounded bg-emerald-500/15 hover:bg-emerald-500/25 text-emerald-400 inline-flex items-center"
                                    title="Connect stream"
                                  >
                                    <Play size={12} />
                                  </button>
                                  <button
                                    type="button"
                                    onClick={async () => {
                                      try {
                                        await channelApi.disconnect(ch.id);
                                        toast.success(`Disconnected CH${ch.channel_number}`);
                                        refetchChannels();
                                      } catch (err: any) {
                                        toast.error(err?.message || 'Failed to disconnect channel');
                                      }
                                    }}
                                    className="p-1 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-300 inline-flex items-center"
                                    title="Disconnect stream"
                                  >
                                    <Square size={12} />
                                  </button>
                                  <button
                                    type="button"
                                    onClick={() => {
                                      setEditingChannel(ch);
                                      setChName(ch.camera_name);
                                      setChMainUrl(ch.main_stream_url);
                                      setChSubUrl(ch.sub_stream_url ?? '');
                                    }}
                                    className="p-1 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-300 inline-flex items-center"
                                    title="Override RTSP URL"
                                  >
                                    <Edit2 size={12} />
                                  </button>
                                </td>
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      </div>
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}

      {/* Add/Edit NVR Modal */}
      {showForm && (
        <div className="fixed inset-0 z-50 bg-black/70 backdrop-blur-sm flex items-center justify-center p-4">
          <div className="bg-zinc-900 border border-zinc-800 rounded-2xl max-w-2xl w-full p-6 space-y-4 max-h-[90vh] overflow-y-auto">
            <h2 className="text-lg font-bold text-zinc-100">
              {editingNvr ? `Edit NVR: ${editingNvr.name}` : 'Register New NVR'}
            </h2>

            <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
              <div>
                <label className="block text-xs text-zinc-400 mb-1">Manufacturer</label>
                <select
                  value={vendor}
                  onChange={(e) => {
                    const v = e.target.value as NvrVendor;
                    setVendor(v);
                    applyProfileDefaults(v);
                  }}
                  className="w-full bg-zinc-950 border border-zinc-800 rounded-lg px-3 py-2 text-sm text-zinc-100"
                >
                  {VENDOR_OPTIONS.map((v) => (
                    <option key={v.value} value={v.value}>
                      {v.label}
                    </option>
                  ))}
                </select>
              </div>

              <div>
                <label className="block text-xs text-zinc-400 mb-1">Model Profile</label>
                <select
                  value={model}
                  onChange={(e) => {
                    setModel(e.target.value);
                    applyProfileDefaults(vendor, e.target.value);
                  }}
                  className="w-full bg-zinc-950 border border-zinc-800 rounded-lg px-3 py-2 text-sm text-zinc-100"
                >
                  {vendorProfiles.map((p) => (
                    <option key={p.model} value={p.model}>
                      {p.model}
                    </option>
                  ))}
                </select>
              </div>

              <div>
                <label className="block text-xs text-zinc-400 mb-1">NVR Name</label>
                <input
                  type="text"
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  placeholder="Main Gate Hikvision NVR"
                  className="w-full bg-zinc-950 border border-zinc-800 rounded-lg px-3 py-2 text-sm text-zinc-100"
                />
              </div>

              <div>
                <label className="block text-xs text-zinc-400 mb-1">IP Address / Hostname</label>
                <input
                  type="text"
                  value={ipAddress}
                  onChange={(e) => setIpAddress(e.target.value)}
                  placeholder="192.168.1.200"
                  className="w-full bg-zinc-950 border border-zinc-800 rounded-lg px-3 py-2 text-sm text-zinc-100 font-mono"
                />
              </div>

              <div>
                <label className="block text-xs text-zinc-400 mb-1">RTSP Port</label>
                <input
                  type="number"
                  value={rtspPort}
                  onChange={(e) => setRtspPort(Number(e.target.value))}
                  className="w-full bg-zinc-950 border border-zinc-800 rounded-lg px-3 py-2 text-sm text-zinc-100 font-mono"
                />
              </div>

              <div>
                <label className="block text-xs text-zinc-400 mb-1">Transport Protocol</label>
                <select
                  value={transport}
                  onChange={(e) => setTransport(e.target.value as 'tcp' | 'udp')}
                  className="w-full bg-zinc-950 border border-zinc-800 rounded-lg px-3 py-2 text-sm text-zinc-100"
                >
                  <option value="tcp">TCP (Recommended)</option>
                  <option value="udp">UDP</option>
                </select>
              </div>

              <div>
                <label className="block text-xs text-zinc-400 mb-1">Username</label>
                <input
                  type="text"
                  value={username}
                  onChange={(e) => setUsername(e.target.value)}
                  placeholder="admin"
                  className="w-full bg-zinc-950 border border-zinc-800 rounded-lg px-3 py-2 text-sm text-zinc-100"
                />
              </div>

              <div>
                <label className="block text-xs text-zinc-400 mb-1">
                  Password {editingNvr?.has_password ? '(leave blank to keep existing)' : ''}
                </label>
                <input
                  type="password"
                  value={password}
                  onChange={(e) => setPassword(e.target.value)}
                  placeholder="••••••••"
                  className="w-full bg-zinc-950 border border-zinc-800 rounded-lg px-3 py-2 text-sm text-zinc-100"
                />
              </div>

              <div>
                <label className="block text-xs text-zinc-400 mb-1">Channel Count</label>
                <input
                  type="number"
                  min={1}
                  max={256}
                  value={channelCount}
                  onChange={(e) => setChannelCount(Number(e.target.value))}
                  className="w-full bg-zinc-950 border border-zinc-800 rounded-lg px-3 py-2 text-sm text-zinc-100 font-mono"
                />
              </div>

              <div>
                <label className="block text-xs text-zinc-400 mb-1">Channel Start Index</label>
                <input
                  type="number"
                  min={0}
                  max={100}
                  value={channelStartIndex}
                  onChange={(e) => setChannelStartIndex(Number(e.target.value))}
                  className="w-full bg-zinc-950 border border-zinc-800 rounded-lg px-3 py-2 text-sm text-zinc-100 font-mono"
                />
              </div>
            </div>

            <div className="space-y-2 pt-1">
              <div>
                <label className="block text-xs text-zinc-400 mb-1">Main Stream URL Template</label>
                <input
                  type="text"
                  value={mainTemplate}
                  onChange={(e) => setMainTemplate(e.target.value)}
                  className="w-full bg-zinc-950 border border-zinc-800 rounded-lg px-3 py-2 text-xs text-zinc-200 font-mono"
                />
              </div>
              <div>
                <label className="block text-xs text-zinc-400 mb-1">Substream URL Template</label>
                <input
                  type="text"
                  value={subTemplate}
                  onChange={(e) => setSubTemplate(e.target.value)}
                  className="w-full bg-zinc-950 border border-zinc-800 rounded-lg px-3 py-2 text-xs text-zinc-200 font-mono"
                />
              </div>
            </div>

            {testResult && (
              <div
                className={`rounded-lg p-3 text-xs border flex items-start gap-2 ${
                  testResult.success
                    ? 'bg-emerald-500/10 border-emerald-500/30 text-emerald-300'
                    : 'bg-red-500/10 border-red-500/30 text-red-300'
                }`}
              >
                {testResult.success ? <CheckCircle2 size={16} /> : <XCircle size={16} />}
                <div>
                  <div className="font-semibold">
                    {testResult.success ? 'Connection Verified' : 'Connection Failed'}
                    {testResult.latency_ms !== null ? ` (${testResult.latency_ms}ms)` : ''}
                  </div>
                  <div className="font-mono text-[11px] opacity-80 mt-0.5">{testResult.tested_url}</div>
                  {testResult.error && <div className="mt-1">{testResult.error}</div>}
                </div>
              </div>
            )}

            <div className="flex items-center justify-between pt-2">
              <button
                type="button"
                onClick={() => testConfigMutation.mutate()}
                disabled={testConfigMutation.isPending || !ipAddress}
                className="px-3 py-2 rounded-lg bg-zinc-800 hover:bg-zinc-700 disabled:opacity-50 text-zinc-200 text-sm flex items-center gap-2"
              >
                <Wifi size={15} />
                {testConfigMutation.isPending ? 'Testing...' : 'Test Connection'}
              </button>

              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={() => setShowForm(false)}
                  className="px-4 py-2 rounded-lg bg-zinc-800 hover:bg-zinc-700 text-zinc-300 text-sm"
                >
                  Cancel
                </button>
                <button
                  type="button"
                  onClick={() => saveNvrMutation.mutate()}
                  disabled={saveNvrMutation.isPending || !name || !ipAddress}
                  className="px-4 py-2 rounded-lg bg-primary-600 hover:bg-primary-500 disabled:opacity-50 text-white text-sm font-medium"
                >
                  {saveNvrMutation.isPending ? 'Saving...' : 'Save NVR'}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* Override Channel RTSP URL Modal */}
      {editingChannel && (
        <div className="fixed inset-0 z-50 bg-black/70 backdrop-blur-sm flex items-center justify-center p-4">
          <div className="bg-zinc-900 border border-zinc-800 rounded-2xl max-w-lg w-full p-6 space-y-4">
            <h2 className="text-lg font-bold text-zinc-100">
              Edit Channel CH{String(editingChannel.channel_number).padStart(2, '0')}
            </h2>
            <div className="space-y-3">
              <div>
                <label className="block text-xs text-zinc-400 mb-1">Camera Name</label>
                <input
                  type="text"
                  value={chName}
                  onChange={(e) => setChName(e.target.value)}
                  className="w-full bg-zinc-950 border border-zinc-800 rounded-lg px-3 py-2 text-sm text-zinc-100"
                />
              </div>
              <div>
                <label className="block text-xs text-zinc-400 mb-1">Main Stream RTSP URL</label>
                <input
                  type="text"
                  value={chMainUrl}
                  onChange={(e) => setChMainUrl(e.target.value)}
                  className="w-full bg-zinc-950 border border-zinc-800 rounded-lg px-3 py-2 text-xs text-zinc-100 font-mono"
                />
              </div>
              <div>
                <label className="block text-xs text-zinc-400 mb-1">Substream RTSP URL</label>
                <input
                  type="text"
                  value={chSubUrl}
                  onChange={(e) => setChSubUrl(e.target.value)}
                  className="w-full bg-zinc-950 border border-zinc-800 rounded-lg px-3 py-2 text-xs text-zinc-100 font-mono"
                />
              </div>
            </div>
            <div className="flex justify-end gap-2 pt-2">
              <button
                type="button"
                onClick={() => setEditingChannel(null)}
                className="px-4 py-2 rounded-lg bg-zinc-800 text-zinc-300 text-sm"
              >
                Cancel
              </button>
              <button
                type="button"
                onClick={() => saveChannelEditMutation.mutate()}
                className="px-4 py-2 rounded-lg bg-primary-600 hover:bg-primary-500 text-white text-sm font-medium"
              >
                Save Channel
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
