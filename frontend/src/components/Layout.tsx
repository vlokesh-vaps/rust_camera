import { useEffect, useRef, useState } from 'react';
import { Outlet, NavLink, useLocation } from 'react-router-dom';
import {
  LayoutDashboard,
  Camera,
  Server,
  FolderOpen,
  Monitor,
  Settings,
  Wifi,
  WifiOff,
  Cpu,
  PanelLeftClose,
  PanelLeft,
  ChevronLeft,
  ChevronRight,
  ShieldCheck,
} from 'lucide-react';
import { useAppStore } from '../hooks/useStore';
import { layoutApi } from '../services/api';
import LiveViewPage from '../pages/LiveViewPage';

const navItems = [
  { to: '/dashboard', icon: LayoutDashboard, label: 'Dashboard', badge: null },
  { to: '/cameras', icon: Camera, label: 'Cameras', badge: 'fleet' },
  { to: '/nvrs', icon: Server, label: 'NVRs', badge: null },
  { to: '/groups', icon: FolderOpen, label: 'Groups', badge: null },
  { to: '/live', icon: Monitor, label: 'Live Matrix', badge: 'live' },
  { to: '/settings', icon: Settings, label: 'Settings', badge: null },
];

export default function Layout() {
  const { stats, resources, isSidebarCollapsed, toggleSidebar } = useAppStore();
  const location = useLocation();
  const isLiveRoute = location.pathname === '/live' || location.pathname.startsWith('/live/');
  const [hasActivatedLive, setHasActivatedLive] = useState(isLiveRoute);
  const liveContainerRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (isLiveRoute) {
      setHasActivatedLive(true);
    }
  }, [isLiveRoute]);

  // Auto-warm saved grid cameras in the background on app launch
  useEffect(() => {
    if (hasActivatedLive) return;
    let active = true;
    layoutApi
      .getDefault()
      .then((layout) => {
        if (!active) return;
        const hasAssigned = Array.isArray(layout.camera_positions)
          && layout.camera_positions.some((p) => Boolean(p.camera_id));
        if (hasAssigned) {
          setHasActivatedLive(true);
        }
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [hasActivatedLive]);

  useEffect(() => {
    if (liveContainerRef.current) {
      liveContainerRef.current.inert = !isLiveRoute;
    }
  }, [isLiveRoute, hasActivatedLive]);

  // Keyboard shortcut listener for Ctrl+B / Cmd+B to toggle sidebar
  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'b') {
        e.preventDefault();
        toggleSidebar();
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [toggleSidebar]);

  return (
    <div className="flex h-screen overflow-hidden bg-zinc-950 text-zinc-100">
      {/* VMS Sidebar */}
      <aside
        className={`relative flex-shrink-0 bg-zinc-900 border-r border-zinc-800/90 flex flex-col transition-all duration-300 ease-in-out z-30 select-none ${
          isSidebarCollapsed ? 'w-16' : 'w-60'
        }`}
      >
        {/* Brand / Logo Header */}
        <div className="h-14 px-3 flex items-center justify-between border-b border-zinc-800/80 bg-zinc-900/90">
          <div className="flex items-center gap-3 overflow-hidden min-w-0">
            <div className="w-9 h-9 bg-primary-600 rounded-lg flex items-center justify-center flex-shrink-0 shadow-lg shadow-primary-600/20 ring-1 ring-primary-400/30">
              <Camera size={19} className="text-white" />
            </div>
            {!isSidebarCollapsed && (
              <div className="truncate">
                <div className="flex items-center gap-1.5">
                  <h1 className="font-bold text-zinc-100 text-sm tracking-tight leading-tight">
                    RTSP VMS
                  </h1>
                  <span className="text-[10px] font-mono font-bold bg-primary-500/20 text-primary-400 px-1 py-0.2 rounded border border-primary-500/30">
                    PRO
                  </span>
                </div>
                <p className="text-[11px] text-zinc-400 truncate">300 Fleet Capacity</p>
              </div>
            )}
          </div>

          {/* Dedicated Sidebar Collapse Button in Sidebar Header */}
          <button
            type="button"
            onClick={toggleSidebar}
            className={`p-1.5 rounded-md text-zinc-400 hover:text-white hover:bg-zinc-800 transition-colors ${
              isSidebarCollapsed ? 'mx-auto' : ''
            }`}
            title={isSidebarCollapsed ? 'Expand Sidebar (Ctrl+B)' : 'Minimize Sidebar (Ctrl+B)'}
          >
            {isSidebarCollapsed ? <PanelLeft size={16} /> : <PanelLeftClose size={16} />}
          </button>
        </div>

        {/* Navigation Items */}
        <nav className="flex-1 px-2 py-3 space-y-1 overflow-y-auto overflow-x-hidden">
          {navItems.map(({ to, icon: Icon, label, badge }) => (
            <NavLink
              key={to}
              to={to}
              className={({ isActive }) =>
                `group relative flex items-center rounded-lg text-sm font-medium transition-all duration-150 ${
                  isSidebarCollapsed ? 'justify-center py-2.5 px-0' : 'px-3 py-2.5 gap-3'
                } ${
                  isActive
                    ? 'bg-primary-600/20 text-primary-400 border border-primary-500/30 shadow-sm'
                    : 'text-zinc-400 hover:bg-zinc-800/80 hover:text-zinc-200 border border-transparent'
                }`
              }
            >
              {({ isActive }) => (
                <>
                  <Icon
                    size={18}
                    className={`flex-shrink-0 transition-transform group-hover:scale-105 ${
                      isActive ? 'text-primary-400' : 'text-zinc-400 group-hover:text-zinc-200'
                    }`}
                  />
                  {!isSidebarCollapsed ? (
                    <div className="flex items-center justify-between flex-1 min-w-0">
                      <span className="truncate">{label}</span>
                      {badge === 'live' && (
                        <span className="flex items-center gap-1 text-[10px] font-semibold font-mono text-emerald-400 bg-emerald-950/60 border border-emerald-800/60 px-1.5 py-0.5 rounded-full">
                          <span className="w-1.5 h-1.5 rounded-full bg-emerald-400 animate-pulse" />
                          LIVE
                        </span>
                      )}
                      {badge === 'fleet' && stats && (
                        <span className="text-[10px] font-mono text-zinc-400 bg-zinc-800 px-1.5 py-0.5 rounded">
                          {stats.total_cameras}
                        </span>
                      )}
                    </div>
                  ) : (
                    /* Floating Tooltip in Collapsed Rail Mode */
                    <div className="absolute left-16 ml-1.5 px-2.5 py-1 bg-zinc-900 text-zinc-100 text-xs rounded-md shadow-xl border border-zinc-700 opacity-0 pointer-events-none group-hover:opacity-100 transition-opacity z-50 whitespace-nowrap flex items-center gap-2">
                      <span>{label}</span>
                      {badge === 'live' && (
                        <span className="w-1.5 h-1.5 rounded-full bg-emerald-400 animate-pulse" />
                      )}
                    </div>
                  )}
                </>
              )}
            </NavLink>
          ))}
        </nav>

        {/* System Status Footer */}
        <div className="p-2.5 border-t border-zinc-800/80 bg-zinc-900/60 space-y-1.5">
          {!isSidebarCollapsed ? (
            <>
              {stats && (
                <div className="space-y-1 text-xs">
                  <div className="flex items-center justify-between text-zinc-400">
                    <span className="flex items-center gap-1.5">
                      <Wifi size={12} className="text-emerald-400" /> Online
                    </span>
                    <span className="font-semibold text-emerald-400 font-mono">
                      {stats.online_cameras}
                    </span>
                  </div>
                  <div className="flex items-center justify-between text-zinc-400">
                    <span className="flex items-center gap-1.5">
                      <WifiOff size={12} className="text-red-400" /> Offline
                    </span>
                    <span className="font-semibold text-red-400 font-mono">
                      {stats.offline_cameras}
                    </span>
                  </div>
                </div>
              )}
              {resources && (
                <div className="pt-1 border-t border-zinc-800/60 flex items-center justify-between text-xs text-zinc-400">
                  <span className="flex items-center gap-1.5">
                    <Cpu size={12} className="text-primary-400" /> CPU
                  </span>
                  <span className="font-mono font-semibold text-zinc-300">
                    {resources.cpu_usage_percent.toFixed(1)}%
                  </span>
                </div>
              )}
              <div className="flex items-center justify-between text-[11px] text-zinc-500 pt-0.5">
                <span className="flex items-center gap-1">
                  <ShieldCheck size={11} className="text-emerald-500" /> VMS v2.0
                </span>
                <span className="font-mono">128-Grid</span>
              </div>
            </>
          ) : (
            /* Collapsed Status Rail Icons */
            <div className="flex flex-col items-center gap-2 py-1">
              <div
                className="w-2.5 h-2.5 rounded-full bg-emerald-500 shadow-[0_0_8px_rgba(16,185,129,0.7)]"
                title={`Online: ${stats?.online_cameras ?? 0}`}
              />
              {stats && stats.offline_cameras > 0 && (
                <div
                  className="w-2.5 h-2.5 rounded-full bg-red-500 shadow-[0_0_8px_rgba(239,68,68,0.7)]"
                  title={`Offline: ${stats.offline_cameras}`}
                />
              )}
              {resources && (
                <div
                  className="text-[9px] font-mono text-zinc-400"
                  title={`CPU: ${resources.cpu_usage_percent.toFixed(0)}%`}
                >
                  {resources.cpu_usage_percent.toFixed(0)}%
                </div>
              )}
            </div>
          )}
        </div>

        {/* Dedicated Sidebar Border Collapse Handle */}
        <button
          type="button"
          onClick={toggleSidebar}
          className="absolute -right-3 top-20 w-6 h-6 rounded-full bg-zinc-800 border border-zinc-700 text-zinc-300 flex items-center justify-center hover:bg-primary-600 hover:text-white hover:border-primary-500 shadow-md transition-all duration-150 z-40"
          title={isSidebarCollapsed ? 'Expand Sidebar (Ctrl+B)' : 'Minimize Sidebar (Ctrl+B)'}
        >
          {isSidebarCollapsed ? <ChevronRight size={13} /> : <ChevronLeft size={13} />}
        </button>
      </aside>

      {/* Main Content Area */}
      <div className="flex-1 flex flex-col overflow-hidden min-w-0 bg-zinc-950">
        {/* Page Viewport */}
        <main className="relative flex-1 overflow-hidden min-h-0 min-w-0 flex flex-col bg-surface-50 text-surface-900">
          <div
            className={
              isLiveRoute
                ? 'hidden'
                : 'relative z-10 flex-1 overflow-y-auto min-h-0 min-w-0 flex flex-col bg-surface-50'
            }
          >
            <Outlet />
          </div>
          {hasActivatedLive && (
            <div
              ref={liveContainerRef}
              aria-hidden={!isLiveRoute}
              className={
                isLiveRoute
                  ? 'relative z-10 flex-1 min-h-0 min-w-0 flex flex-col'
                  : 'absolute inset-0 z-0 opacity-0 pointer-events-none overflow-hidden flex flex-col'
              }
            >
              <LiveViewPage isPageActive={isLiveRoute} />
            </div>
          )}
        </main>
      </div>
    </div>
  );
}
