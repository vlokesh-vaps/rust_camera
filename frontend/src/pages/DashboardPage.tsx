import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useNavigate, Link } from 'react-router-dom';
import {
  Camera,
  Wifi,
  WifiOff,
  AlertTriangle,
  Activity,
  FolderOpen,
  Folder,
  Loader2,
  TrendingUp,
  Cpu,
  RefreshCw,
  Search,
  ExternalLink,
  Layers,
  CheckCircle2,
  XCircle,
} from 'lucide-react';
import { dashboardApi, systemApi, groupApi, cameraApi } from '../services/api';
import { useAppStore } from '../hooks/useStore';
import { useEffect, useState } from 'react';
import type { CameraGroup, Camera as CameraType } from '../types';

export default function DashboardPage() {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { stats, setStats, resources, setSelectedGroupId } = useAppStore();
  const [sidebarTab, setSidebarTab] = useState<'groups' | 'cameras'>('groups');
  const [cameraSearch, setCameraSearch] = useState('');

  const { data: fetchedStats, isLoading } = useQuery({
    queryKey: ['dashboard-stats'],
    queryFn: dashboardApi.getStats,
    refetchInterval: 10_000,
  });

  const { data: sysResources } = useQuery({
    queryKey: ['system-resources'],
    queryFn: systemApi.resources,
    refetchInterval: 15_000,
  });

  const { data: groups = [] } = useQuery({
    queryKey: ['groups'],
    queryFn: groupApi.list,
  });

  const { data: cameras = [] } = useQuery({
    queryKey: ['cameras'],
    queryFn: cameraApi.list,
  });

  useEffect(() => {
    if (fetchedStats) setStats(fetchedStats);
  }, [fetchedStats, setStats]);

  const displayStats = stats ?? fetchedStats;
  const displayResources = resources ?? sysResources;

  // Jump to live view filtered by group
  const handleOpenGroupLive = (groupId: string) => {
    setSelectedGroupId(groupId);
    navigate(`/live?group=${groupId}`);
  };

  const filteredCameras = cameras.filter((c) =>
    c.name.toLowerCase().includes(cameraSearch.toLowerCase()) ||
    c.ip_address.includes(cameraSearch) ||
    (c.group_name && c.group_name.toLowerCase().includes(cameraSearch.toLowerCase()))
  );

  const statCards = displayStats
    ? [
        {
          label: 'Total Cameras',
          value: displayStats.total_cameras,
          icon: Camera,
          iconBg: 'bg-primary-100',
          iconColor: 'text-primary-600',
          subtitle: `${displayStats.total_groups} groups`,
        },
        {
          label: 'Online',
          value: displayStats.online_cameras,
          icon: Wifi,
          iconBg: 'bg-green-100',
          iconColor: 'text-green-600',
          subtitle: `${displayStats.active_streams} streaming`,
        },
        {
          label: 'Offline',
          value: displayStats.offline_cameras,
          icon: WifiOff,
          iconBg: 'bg-red-100',
          iconColor: 'text-red-600',
          subtitle: 'Not connected',
        },
        {
          label: 'Connecting',
          value: displayStats.connecting_cameras,
          icon: Activity,
          iconBg: 'bg-amber-100',
          iconColor: 'text-amber-600',
          subtitle: 'In progress',
        },
        {
          label: 'Errors',
          value: displayStats.error_cameras,
          icon: AlertTriangle,
          iconBg: 'bg-red-100',
          iconColor: 'text-red-600',
          subtitle: 'Need attention',
        },
        {
          label: 'Active Streams',
          value: displayStats.active_streams,
          icon: TrendingUp,
          iconBg: 'bg-primary-100',
          iconColor: 'text-primary-600',
          subtitle: 'Live now',
        },
      ]
    : [];

  return (
    <div className="flex h-full overflow-hidden">
      {/* Main Dashboard Overview Area */}
      <div className="flex-1 p-6 space-y-6 overflow-y-auto">
        <div className="flex items-center justify-between">
          <div>
            <h2 className="text-2xl font-bold text-surface-900">Dashboard</h2>
            <p className="text-surface-500 text-sm mt-0.5">System overview and camera fleet status</p>
          </div>
          <button
            className="btn-secondary btn-sm"
            onClick={() => {
              queryClient.invalidateQueries({ queryKey: ['dashboard-stats'] });
              queryClient.invalidateQueries({ queryKey: ['system-resources'] });
              queryClient.invalidateQueries({ queryKey: ['groups'] });
              queryClient.invalidateQueries({ queryKey: ['cameras'] });
            }}
          >
            <RefreshCw size={14} />
            Refresh
          </button>
        </div>

        {isLoading && !displayStats ? (
          <div className="flex items-center justify-center h-40">
            <Loader2 className="animate-spin text-primary-500" size={32} />
          </div>
        ) : (
          <>
            {/* Stat cards */}
            <div className="grid grid-cols-2 md:grid-cols-3 xl:grid-cols-6 gap-4">
              {statCards.map((card) => (
                <div key={card.label} className="stat-card">
                  <div className={`stat-icon ${card.iconBg}`}>
                    <card.icon size={22} className={card.iconColor} />
                  </div>
                  <div className="min-w-0">
                    <p className="text-2xl font-bold text-surface-900">{card.value}</p>
                    <p className="text-sm font-medium text-surface-700 truncate">{card.label}</p>
                    <p className="text-xs text-surface-400 truncate">{card.subtitle}</p>
                  </div>
                </div>
              ))}
            </div>

            {/* System Resources */}
            {displayResources && (
              <div className="card">
                <div className="card-header">
                  <h3 className="font-semibold text-surface-900 flex items-center gap-2">
                    <Cpu size={18} className="text-primary-500" />
                    System Resources
                  </h3>
                </div>
                <div className="card-body">
                  <div className="grid grid-cols-1 md:grid-cols-3 gap-6">
                    {/* CPU */}
                    <div>
                      <div className="flex justify-between text-sm mb-2">
                        <span className="font-medium text-surface-700">CPU Usage</span>
                        <span className="font-semibold">{displayResources.cpu_usage_percent.toFixed(1)}%</span>
                      </div>
                      <div className="h-2 bg-surface-200 rounded-full overflow-hidden">
                        <div
                          className={`h-full rounded-full transition-all duration-500 ${
                            displayResources.cpu_usage_percent > 80
                              ? 'bg-red-500'
                              : displayResources.cpu_usage_percent > 60
                              ? 'bg-amber-500'
                              : 'bg-primary-500'
                          }`}
                          style={{ width: `${Math.min(displayResources.cpu_usage_percent, 100)}%` }}
                        />
                      </div>
                    </div>

                    {/* Memory */}
                    <div>
                      <div className="flex justify-between text-sm mb-2">
                        <span className="font-medium text-surface-700">Memory</span>
                        <span className="font-semibold">
                          {displayResources.memory_used_mb} / {displayResources.memory_total_mb} MB
                        </span>
                      </div>
                      <div className="h-2 bg-surface-200 rounded-full overflow-hidden">
                        <div
                          className={`h-full rounded-full transition-all duration-500 ${
                            displayResources.memory_usage_percent > 85
                              ? 'bg-red-500'
                              : 'bg-blue-500'
                          }`}
                          style={{ width: `${Math.min(displayResources.memory_usage_percent, 100)}%` }}
                        />
                      </div>
                    </div>

                    {/* Active Streams */}
                    <div>
                      <div className="flex justify-between text-sm mb-2">
                        <span className="font-medium text-surface-700">Active Streams</span>
                        <span className="font-semibold">
                          {displayResources.active_streams} / 300
                        </span>
                      </div>
                      <div className="h-2 bg-surface-200 rounded-full overflow-hidden">
                        <div
                          className="h-full bg-green-500 rounded-full transition-all duration-500"
                          style={{ width: `${(displayResources.active_streams / 300) * 100}%` }}
                        />
                      </div>
                    </div>
                  </div>
                </div>
              </div>
            )}

            {/* Quick Actions */}
            <div className="card">
              <div className="card-header">
                <h3 className="font-semibold text-surface-900">Quick Actions</h3>
              </div>
              <div className="card-body">
                <div className="flex flex-wrap gap-3">
                  <Link to="/cameras" className="btn-primary">
                    <Camera size={16} />
                    Manage Cameras
                  </Link>
                  <Link to="/live" className="btn-secondary">
                    <Activity size={16} />
                    Live View Fleet
                  </Link>
                  <Link to="/groups" className="btn-secondary">
                    <FolderOpen size={16} />
                    Manage Groups
                  </Link>
                </div>
              </div>
            </div>
          </>
        )}
      </div>

      {/* Dashboard Sidebar: Camera Fleet & Groups */}
      <aside className="w-80 flex-shrink-0 bg-white border-l border-surface-200 flex flex-col overflow-hidden shadow-sm">
        {/* Sidebar Header */}
        <div className="p-4 border-b border-surface-100 flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Layers size={18} className="text-primary-500" />
            <h3 className="font-bold text-surface-900 text-sm">Fleet & Groups</h3>
          </div>
          <span className="badge bg-primary-50 text-primary-600 font-mono text-xs px-2 py-0.5">
            {cameras.length} Cams
          </span>
        </div>

        {/* Tab switch */}
        <div className="px-4 pt-3 pb-2 border-b border-surface-100 flex gap-2">
          <button
            className={`flex-1 py-1.5 px-3 rounded-lg text-xs font-semibold transition-all flex items-center justify-center gap-1.5 ${
              sidebarTab === 'groups'
                ? 'bg-primary-500 text-white shadow-sm'
                : 'bg-surface-100 text-surface-600 hover:bg-surface-200'
            }`}
            onClick={() => setSidebarTab('groups')}
          >
            <Folder size={13} />
            Groups ({groups.length})
          </button>
          <button
            className={`flex-1 py-1.5 px-3 rounded-lg text-xs font-semibold transition-all flex items-center justify-center gap-1.5 ${
              sidebarTab === 'cameras'
                ? 'bg-primary-500 text-white shadow-sm'
                : 'bg-surface-100 text-surface-600 hover:bg-surface-200'
            }`}
            onClick={() => setSidebarTab('cameras')}
          >
            <Camera size={13} />
            Cameras ({cameras.length})
          </button>
        </div>

        {/* Tab Content */}
        {sidebarTab === 'groups' ? (
          <div className="flex-1 overflow-y-auto p-3 space-y-2.5">
            {groups.length === 0 ? (
              <div className="p-6 text-center text-xs text-surface-400">
                No groups created yet. Manage groups to organize cameras.
              </div>
            ) : (
              groups.map((group) => {
                const groupCams = cameras.filter((c) => c.group_id === group.id);
                const onlineCount = groupCams.filter((c) => c.status?.connection_status === 'connected').length;
                return (
                  <div
                    key={group.id}
                    className="p-3 rounded-xl border border-surface-200 hover:border-primary-300 hover:shadow-sm bg-surface-50/50 transition-all"
                  >
                    <div className="flex items-center justify-between mb-1.5">
                      <div className="flex items-center gap-2 min-w-0">
                        <span
                          className="w-2.5 h-2.5 rounded-full flex-shrink-0"
                          style={{ backgroundColor: group.color || '#f97316' }}
                        />
                        <h4 className="text-xs font-bold text-surface-900 truncate">{group.group_name}</h4>
                      </div>
                      <span className="text-[11px] font-mono text-surface-500">
                        {groupCams.length} cams
                      </span>
                    </div>

                    <div className="flex items-center justify-between text-[11px] text-surface-500 mt-2 pt-2 border-t border-surface-100">
                      <div className="flex items-center gap-1.5">
                        <span className="w-1.5 h-1.5 rounded-full bg-emerald-500" />
                        <span>{onlineCount} online</span>
                      </div>
                      <button
                        className="btn-ghost btn-sm text-[11px] py-0.5 px-2 text-primary-600 hover:bg-primary-50 rounded flex items-center gap-1 font-semibold"
                        onClick={() => handleOpenGroupLive(group.id)}
                        title="Open Live View in smart grid"
                      >
                        Live Grid <ExternalLink size={10} />
                      </button>
                    </div>
                  </div>
                );
              })
            )}
          </div>
        ) : (
          <div className="flex-1 flex flex-col overflow-hidden">
            {/* Camera search */}
            <div className="p-3 border-b border-surface-100">
              <div className="relative">
                <Search size={14} className="absolute left-2.5 top-1/2 -translate-y-1/2 text-surface-400" />
                <input
                  type="text"
                  placeholder="Filter cameras..."
                  value={cameraSearch}
                  onChange={(e) => setCameraSearch(e.target.value)}
                  className="input pl-8 py-1.5 text-xs"
                />
              </div>
            </div>

            <div className="flex-1 overflow-y-auto divide-y divide-surface-100">
              {filteredCameras.length === 0 ? (
                <div className="p-6 text-center text-xs text-surface-400">
                  No matching cameras found.
                </div>
              ) : (
                filteredCameras.map((cam) => {
                  const isOnline = cam.status?.connection_status === 'connected';
                  return (
                    <div
                      key={cam.id}
                      className="px-3.5 py-2.5 hover:bg-surface-50 flex items-center justify-between gap-2 transition-colors cursor-pointer"
                      onClick={() => navigate('/live')}
                    >
                      <div className="min-w-0 flex items-center gap-2.5">
                        <span
                          className={`w-2 h-2 rounded-full flex-shrink-0 ${
                            isOnline ? 'bg-emerald-500 shadow-sm' : 'bg-red-400'
                          }`}
                        />
                        <div className="min-w-0">
                          <p className="text-xs font-semibold text-surface-800 truncate">{cam.name}</p>
                          <p className="text-[10px] text-surface-400 font-mono truncate">
                            {cam.ip_address} {cam.group_name && `· ${cam.group_name}`}
                          </p>
                        </div>
                      </div>

                      <span
                        className={`text-[9px] px-1.5 py-0.5 rounded font-mono font-medium uppercase tracking-wider flex-shrink-0 ${
                          isOnline ? 'bg-emerald-50 text-emerald-700' : 'bg-red-50 text-red-700'
                        }`}
                      >
                        {isOnline ? 'Online' : 'Offline'}
                      </span>
                    </div>
                  );
                })
              )}
            </div>
          </div>
        )}

        {/* Sidebar Footer */}
        <div className="p-3 border-t border-surface-100 bg-surface-50 text-[11px] text-surface-500 flex items-center justify-between">
          <span className="flex items-center gap-1.5">
            <span className="w-2 h-2 rounded-full bg-emerald-500 animate-pulse" />
            {cameras.filter((c) => c.status?.connection_status === 'connected').length} Active
          </span>
          <button
            className="text-primary-600 hover:underline font-semibold"
            onClick={() => navigate('/live')}
          >
            Open Fleet View →
          </button>
        </div>
      </aside>
    </div>
  );
}
