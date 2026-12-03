import { useState, useEffect, useRef, useCallback } from 'react';
import { useSearchParams } from 'react-router-dom';
import { useQuery, useMutation } from '@tanstack/react-query';
import {
  Minimize2,
  Grid,
  Plus,
  Trash2,
  Camera,
  PlaySquare,
  Check,
  Layers,
  Folder,
  X,
  ChevronLeft,
  ChevronRight,
} from 'lucide-react';
import toast from 'react-hot-toast';
import { cameraApi, groupApi, layoutApi } from '../services/api';
import { useAppStore } from '../hooks/useStore';
import WebRtcPlayer from '../components/WebRtcPlayer';
import type { Camera as CameraType, GridSize } from '../types';

const GRID_OPTIONS: GridSize[] = [1, 4, 9, 16, 25, 32, 36, 64, 80, 128];
const PAGED_PAGE_SIZE = 16; // Best GPU/CPU balance for 64/80/128-camera walls (4x4 active decoders per page)
const MAX_WARM_PAGES = 2; // Keep current + previous page warm (max 32 decoders) on paged walls

export function getSmartGridSize(count: number): GridSize {
  if (count <= 1) return 1;
  if (count <= 4) return 4;
  if (count <= 9) return 9;
  if (count <= 16) return 16;
  if (count <= 25) return 25;
  if (count <= 32) return 32;
  if (count <= 36) return 36;
  if (count <= 64) return 64;
  if (count <= 80) return 80;
  return 128;
}

interface LiveViewPageProps {
  isPageActive?: boolean;
}

export default function LiveViewPage({ isPageActive = true }: LiveViewPageProps) {
  const [searchParams, setSearchParams] = useSearchParams();
  const {
    cameras: storeCameras,
    setCameras,
    currentGridSize,
    setGridSize,
    gridPositions,
    setGridPositions,
    assignCameraToSlot,
    selectedGroupId,
    setSelectedGroupId,
    isFleetSidebarCollapsed,
    toggleFleetSidebar,
  } = useAppStore();
  const [fullscreenSlot, setFullscreenSlot] = useState<number | null>(null);
  const [draggingCameraId, setDraggingCameraId] = useState<string | null>(null);
  const [selectingSlot, setSelectingSlot] = useState<number | null>(null);
  const [currentPage, setCurrentPage] = useState(0);
  const [warmPages, setWarmPages] = useState<number[]>([0]);
  const layoutHydratedRef = useRef(false);

  const { data: cameras = [] } = useQuery({
    queryKey: ['cameras'],
    queryFn: cameraApi.list,
  });

  useEffect(() => {
    if (cameras.length > 0 && storeCameras.length === 0) {
      setCameras(cameras);
    }
  }, [cameras, storeCameras.length, setCameras]);

  const { data: groups = [] } = useQuery({
    queryKey: ['groups'],
    queryFn: groupApi.list,
  });

  // Load persisted grid layout from SQLite once on mount
  useEffect(() => {
    let active = true;
    layoutApi
      .getDefault()
      .then((layout) => {
        if (!active || layoutHydratedRef.current) return;
        layoutHydratedRef.current = true;
        if (GRID_OPTIONS.includes(layout.grid_size as GridSize)) {
          setGridSize(layout.grid_size as GridSize);
        }
        if (Array.isArray(layout.camera_positions) && layout.camera_positions.length > 0) {
          const seenCameraIds = new Set<string>();
          const deduped = layout.camera_positions.map((pos) => {
            if (pos.camera_id && seenCameraIds.has(pos.camera_id)) {
              return { ...pos, camera_id: null };
            }
            if (pos.camera_id) {
              seenCameraIds.add(pos.camera_id);
            }
            return pos;
          });
          setGridPositions(deduped);
        }
      })
      .catch(() => {
        layoutHydratedRef.current = true;
      });
    return () => {
      active = false;
    };
  }, [setGridSize, setGridPositions]);

  // Debounced persist of grid size & slot assignments
  useEffect(() => {
    if (!layoutHydratedRef.current) return;
    const timer = setTimeout(() => {
      layoutApi.saveDefault(currentGridSize, gridPositions).catch(() => {});
    }, 600);
    return () => clearTimeout(timer);
  }, [currentGridSize, gridPositions]);

  // Handle URL param for ?group=... only while Live Matrix route is active
  useEffect(() => {
    if (!isPageActive) return;
    const groupFromUrl = searchParams.get('group');
    if (groupFromUrl) {
      setSelectedGroupId(groupFromUrl);
    }
  }, [isPageActive, searchParams, setSelectedGroupId]);

  // Reset page when grid size changes
  useEffect(() => {
    setCurrentPage(0);
    setWarmPages([0]);
  }, [currentGridSize]);

  // Escape exits solo zoom view only while Live Matrix is active
  useEffect(() => {
    if (!isPageActive || fullscreenSlot === null) return;
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setFullscreenSlot(null);
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [isPageActive, fullscreenSlot]);

  const connectMutation = useMutation({
    mutationFn: cameraApi.connect,
    onError: (err: Error) => toast.error(err.message),
  });

  const allCams = storeCameras.length > 0 ? storeCameras : cameras;

  const activeCams = selectedGroupId
    ? allCams.filter((c) => c.group_id === selectedGroupId)
    : allCams;

  const isPagedWall = currentGridSize === 64 || currentGridSize === 128;
  const totalPages = isPagedWall ? Math.ceil(currentGridSize / PAGED_PAGE_SIZE) : 1;
  const safePage = Math.min(currentPage, totalPages - 1);
  const startSlot = isPagedWall ? safePage * PAGED_PAGE_SIZE : 0;
  const visibleCount = isPagedWall ? Math.min(PAGED_PAGE_SIZE, currentGridSize - startSlot) : currentGridSize;

  useEffect(() => {
    if (!isPagedWall) return;
    setWarmPages((prev) => {
      const next = [safePage, ...prev.filter((p) => p !== safePage && p < totalPages)].slice(
        0,
        MAX_WARM_PAGES
      );
      if (next.length === prev.length && next.every((p, idx) => p === prev[idx])) {
        return prev;
      }
      return next;
    });
  }, [isPagedWall, safePage, totalPages]);

  const cols = isPagedWall
    ? 4
    : currentGridSize === 1
    ? 1
    : currentGridSize === 4
    ? 2
    : currentGridSize === 9
    ? 3
    : currentGridSize === 16
    ? 4
    : currentGridSize === 25
    ? 5
    : currentGridSize === 32
    ? 8
    : currentGridSize === 36
    ? 6
    : currentGridSize === 80
    ? 10
    : Math.round(Math.sqrt(visibleCount));

  const rows = isPagedWall
    ? 4
    : currentGridSize === 1
    ? 1
    : currentGridSize === 4
    ? 2
    : currentGridSize === 9
    ? 3
    : currentGridSize === 16
    ? 4
    : currentGridSize === 25
    ? 5
    : currentGridSize === 32
    ? 4
    : currentGridSize === 36
    ? 6
    : currentGridSize === 80
    ? 8
    : Math.ceil(visibleCount / cols);

  const isCompact = !isPagedWall && currentGridSize >= 16;
  const isUltraCompact = !isPagedWall && currentGridSize >= 32;
  const isNano = !isPagedWall && currentGridSize >= 80;

  const ensureWorkerConnected = (cam: CameraType | undefined) => {
    if (cam && cam.enabled && cam.status?.connection_status !== 'connected') {
      connectMutation.mutate(cam.id);
    }
  };

  const handleSelectGroup = (groupId: string | null) => {
    setSelectedGroupId(groupId);
    setCurrentPage(0);
    if (groupId) {
      setSearchParams({ group: groupId });
      const groupCams = allCams.filter((c) => c.group_id === groupId);
      const targetSize = getSmartGridSize(groupCams.length);
      setGridSize(targetSize);

      for (let i = 0; i < targetSize; i++) {
        if (i < groupCams.length) {
          assignCameraToSlot(i, groupCams[i].id);
          ensureWorkerConnected(groupCams[i]);
        } else {
          assignCameraToSlot(i, null);
        }
      }

      const groupObj = groups.find((g) => g.id === groupId);
      toast.success(
        `Switched to ${groupObj?.group_name || 'Group'} (${groupCams.length} cams, ${targetSize} Grid)`
      );
    } else {
      setSearchParams({});
      toast('Showing All Cameras');
    }
  };

  const handleDrop = (slot: number, cameraId: string) => {
    const cam = allCams.find((c) => c.id === cameraId);
    const existingSlot = gridPositions.find((p) => p.camera_id === cameraId && p.slot !== slot);
    if (existingSlot) {
      assignCameraToSlot(existingSlot.slot, null);
    }
    assignCameraToSlot(slot, cameraId);
    ensureWorkerConnected(cam);
    if (cam) {
      toast.success(
        existingSlot
          ? `Moved ${cam.name} from slot #${existingSlot.slot + 1} to slot #${slot + 1}`
          : `Assigned ${cam.name} to slot #${slot + 1}`
      );
    }
  };

  // Removing a tile only clears the UI slot — never kills backend RTSP ingestion!
  const removeFromSlot = (slot: number) => {
    assignCameraToSlot(slot, null);
  };

  const assignToFirstEmptySlot = (cameraId: string) => {
    let targetSlot = -1;
    for (let i = 0; i < currentGridSize; i++) {
      const pos = gridPositions.find((p) => p.slot === i);
      if (!pos || !pos.camera_id) {
        targetSlot = i;
        break;
      }
    }

    if (targetSlot === -1) {
      toast.error('All slots are occupied. Clear a slot or increase grid size.');
      return;
    }

    handleDrop(targetSlot, cameraId);
  };

  const handleAutoFill = () => {
    const unassigned = activeCams.filter(
      (c) => !gridPositions.some((p) => p.camera_id === c.id)
    );
    if (unassigned.length === 0) {
      toast('All cameras are already placed in the grid.');
      return;
    }

    let count = 0;
    for (let i = 0; i < currentGridSize && unassigned.length > 0; i++) {
      const pos = gridPositions.find((p) => p.slot === i);
      if (!pos || !pos.camera_id) {
        const nextCam = unassigned.shift()!;
        assignCameraToSlot(i, nextCam.id);
        ensureWorkerConnected(nextCam);
        count++;
      }
    }
    toast.success(`Assigned ${count} camera(s) to grid`);
  };

  const handleClearAll = () => {
    for (let i = 0; i < currentGridSize; i++) {
      assignCameraToSlot(i, null);
    }
    toast('Cleared all grid slots (cameras stay live in background)');
  };

  return (
    <div className="p-3 h-full flex flex-col gap-2.5 min-h-0 bg-zinc-950 text-zinc-100 select-none">
      {/* VMS Video Matrix Toolbar */}
      <div className="flex flex-col gap-2 bg-zinc-900/90 p-2.5 rounded-xl border border-zinc-800/80 shadow-lg flex-shrink-0">
        <div className="flex items-center gap-3 flex-wrap">
          <div className="flex items-center gap-2 mr-1">
            <div className="w-7 h-7 rounded-lg bg-primary-600/30 border border-primary-500/40 flex items-center justify-center text-primary-400">
              <Grid size={15} />
            </div>
            <div>
              <h2 className="text-sm font-bold text-zinc-100 leading-tight">VMS Video Wall</h2>
              <p className="text-[10px] text-zinc-400 font-mono">
                {isPagedWall
                  ? `${currentGridSize}-Matrix · Paged 4×4 (Slots ${startSlot + 1}–${startSlot + visibleCount})`
                  : currentGridSize === 80
                  ? '80-Camera Grid (10×8)'
                  : `${currentGridSize}-Camera Grid`}
              </p>
            </div>
          </div>

          {/* Grid Size Selector */}
          <div className="flex items-center gap-0.5 bg-zinc-950 p-1 rounded-lg border border-zinc-800/90">
            {GRID_OPTIONS.map((size) => {
              const isSelected = currentGridSize === size;
              return (
                <button
                  key={size}
                  className={`px-2 py-0.5 rounded text-xs font-semibold font-mono transition-all ${
                    isSelected
                      ? 'bg-primary-600 text-white shadow-sm ring-1 ring-primary-400'
                      : 'text-zinc-400 hover:text-zinc-200 hover:bg-zinc-850'
                  }`}
                  onClick={() => setGridSize(size)}
                  title={`${size} Camera Grid Layout ${
                    size === 80
                      ? '(10×8 Single Display)'
                      : size >= 64
                      ? '(Paged 4×4 Smooth Mode)'
                      : ''
                  }`}
                >
                  {size}
                </button>
              );
            })}
          </div>

          {/* Paged Matrix Controls for 64 / 128 Walls */}
          {isPagedWall && (
            <div className="flex items-center gap-1 bg-zinc-950 px-1.5 py-1 rounded-lg border border-zinc-800">
              <button
                type="button"
                disabled={safePage === 0}
                onClick={() => setCurrentPage((p) => Math.max(0, p - 1))}
                className="p-0.5 rounded text-zinc-300 hover:bg-zinc-800 disabled:opacity-35"
                title="Previous Wall Page"
              >
                <ChevronLeft size={14} />
              </button>
              <div className="flex items-center gap-0.5">
                {Array.from({ length: totalPages }, (_, idx) => (
                  <button
                    key={idx}
                    type="button"
                    onClick={() => setCurrentPage(idx)}
                    className={`px-1.5 py-0.5 rounded text-[11px] font-mono font-semibold transition-colors ${
                      safePage === idx
                        ? 'bg-primary-600 text-white'
                        : 'text-zinc-400 hover:bg-zinc-800 hover:text-zinc-200'
                    }`}
                    title={`Slots ${idx * PAGED_PAGE_SIZE + 1}–${(idx + 1) * PAGED_PAGE_SIZE}`}
                  >
                    P{idx + 1}
                  </button>
                ))}
              </div>
              <button
                type="button"
                disabled={safePage >= totalPages - 1}
                onClick={() => setCurrentPage((p) => Math.min(totalPages - 1, p + 1))}
                className="p-0.5 rounded text-zinc-300 hover:bg-zinc-800 disabled:opacity-35"
                title="Next Wall Page"
              >
                <ChevronRight size={14} />
              </button>
            </div>
          )}

          {/* Quick Actions */}
          <div className="flex items-center gap-1.5 ml-1">
            <button
              className="px-2.5 py-1 text-xs font-medium rounded-lg bg-zinc-800 hover:bg-zinc-700 text-zinc-200 border border-zinc-700/60 transition-colors flex items-center gap-1 shadow-sm"
              onClick={handleAutoFill}
              title="Auto-fill empty slots with available cameras"
            >
              <PlaySquare size={13} className="text-primary-400" />
              <span>Auto-Fill</span>
            </button>
            <button
              className="px-2 py-1 text-xs font-medium rounded-lg bg-zinc-800/60 hover:bg-red-950/60 hover:text-red-400 text-zinc-400 border border-zinc-700/40 hover:border-red-800/60 transition-colors flex items-center gap-1"
              onClick={handleClearAll}
              title="Clear slots from wall"
            >
              <Trash2 size={13} />
              <span>Clear</span>
            </button>

            <button
              type="button"
              onClick={toggleFleetSidebar}
              className={`px-2.5 py-1 text-xs font-medium rounded-lg border flex items-center gap-1.5 transition-all shadow-sm ${
                isFleetSidebarCollapsed
                  ? 'bg-zinc-800 text-zinc-300 border-zinc-700 hover:bg-zinc-700 hover:text-white'
                  : 'bg-primary-600/20 text-primary-300 border-primary-500/40 hover:bg-primary-600/30'
              }`}
              title={
                isFleetSidebarCollapsed
                  ? 'Show Camera Fleet Panel'
                  : 'Minimize Fleet Panel (Expand Video Wall Edge-to-Edge)'
              }
            >
              <Layers size={13} className={isFleetSidebarCollapsed ? 'text-zinc-400' : 'text-primary-400'} />
              <span>{isFleetSidebarCollapsed ? 'Show Fleet' : 'Hide Fleet'}</span>
              <span className="font-mono text-[10px] bg-zinc-950 px-1 py-0.2 rounded text-zinc-300 border border-zinc-800">
                {activeCams.length}
              </span>
            </button>
          </div>

          <div className="ml-auto flex items-center gap-3 text-xs text-zinc-400 font-mono">
            <span className="flex items-center gap-1.5">
              <span className="w-2 h-2 rounded-full bg-emerald-500 shadow-[0_0_8px_rgba(16,185,129,0.8)] animate-pulse" />
              <span className="text-zinc-200 font-semibold">
                {activeCams.filter((c) => c.status?.connection_status === 'connected').length}
              </span>
              <span>Live Ingesting</span>
            </span>
            <span>·</span>
            <span>{activeCams.length} Available</span>
          </div>
        </div>

        {/* Dynamic Group Filter Bar */}
        {groups.length > 0 && (
          <div className="flex items-center gap-1.5 overflow-x-auto pt-1.5 border-t border-zinc-800/70">
            <span className="text-[11px] font-semibold text-zinc-400 uppercase tracking-wider mr-1 flex items-center gap-1 flex-shrink-0">
              <Folder size={12} className="text-zinc-500" /> Groups:
            </span>
            <button
              className={`px-2.5 py-0.5 rounded-full text-xs font-medium transition-all flex-shrink-0 ${
                selectedGroupId === null
                  ? 'bg-primary-600 text-white shadow-sm'
                  : 'bg-zinc-800 text-zinc-300 hover:bg-zinc-750 border border-zinc-700/60'
              }`}
              onClick={() => handleSelectGroup(null)}
            >
              All Cameras ({allCams.length})
            </button>
            {groups.map((group) => {
              const count = allCams.filter((c) => c.group_id === group.id).length;
              const isSelected = selectedGroupId === group.id;
              return (
                <button
                  key={group.id}
                  className={`px-2.5 py-0.5 rounded-full text-xs font-medium transition-all flex items-center gap-1.5 flex-shrink-0 ${
                    isSelected
                      ? 'bg-primary-600 text-white shadow-sm'
                      : 'bg-zinc-800 text-zinc-300 hover:bg-zinc-750 border border-zinc-700/60'
                  }`}
                  onClick={() => handleSelectGroup(group.id)}
                  title={`Smart Grid: auto-sizes to fit ${count} cameras (${getSmartGridSize(count)} Grid)`}
                >
                  <span
                    className="w-2 h-2 rounded-full inline-block flex-shrink-0"
                    style={{ backgroundColor: group.color || '#f97316' }}
                  />
                  <span>{group.group_name}</span>
                  <span
                    className={`text-[10px] px-1 rounded-full font-mono ${
                      isSelected ? 'bg-white/20 text-white' : 'bg-zinc-700 text-zinc-300'
                    }`}
                  >
                    {count}
                  </span>
                </button>
              );
            })}
          </div>
        )}
      </div>

      {/* Main Workspace */}
      <div className="flex gap-2.5 flex-1 overflow-hidden min-h-0">
        <div className="relative flex-1 overflow-auto bg-zinc-950 rounded-xl p-1.5 border border-zinc-800/90 shadow-2xl flex flex-col min-h-0 min-w-0">
          {fullscreenSlot !== null && (
            <div className="relative w-full h-full bg-black rounded-lg overflow-hidden flex-1 min-h-0 ring-1 ring-primary-500/50 z-20">
              <CameraCell
                key={`solo-${fullscreenSlot}`}
                slot={fullscreenSlot}
                camera={
                  allCams.find(
                    (c) =>
                      c.id ===
                      gridPositions.find((p) => p.slot === fullscreenSlot)?.camera_id
                  ) ?? null
                }
                allCameras={allCams}
                onRemove={() => removeFromSlot(fullscreenSlot)}
                onDrop={(camId) => handleDrop(fullscreenSlot, camId)}
                draggingCameraId={draggingCameraId}
                isFullscreen
                isPageActive={isPageActive}
                isGridForeground={isPageActive}
                defaultProfile="main"
              />
              <div className="absolute top-3 right-3 flex items-center gap-2 z-30">
                <span className="text-[10px] font-mono bg-black/70 text-zinc-300 px-2 py-1 rounded border border-zinc-700 backdrop-blur-sm">
                  Press Esc to exit
                </span>
                <button
                  type="button"
                  className="px-3 py-1 bg-zinc-800 hover:bg-zinc-700 text-zinc-100 rounded-md text-xs font-semibold shadow-xl border border-zinc-600 transition-colors flex items-center gap-1.5"
                  onClick={() => setFullscreenSlot(null)}
                >
                  <Minimize2 size={13} className="text-primary-400" />
                  Exit Solo Zoom
                </button>
              </div>
            </div>
          )}
          {(isPagedWall ? warmPages : [0]).map((pageIdx) => {
            const pageStart = isPagedWall ? pageIdx * PAGED_PAGE_SIZE : 0;
            const pageCount = isPagedWall
              ? Math.min(PAGED_PAGE_SIZE, currentGridSize - pageStart)
              : currentGridSize;
            const isActiveGridLayer =
              fullscreenSlot === null && (!isPagedWall || pageIdx === safePage);
            return (
              <div
                key={isPagedWall ? `page-${pageIdx}` : 'single-grid'}
                aria-hidden={!isActiveGridLayer}
                className={`grid ${
                  isNano ? 'gap-0.5' : isUltraCompact ? 'gap-1' : 'gap-1.5'
                } flex-1 w-full h-full min-h-0 min-w-0 ${
                  isActiveGridLayer
                    ? 'relative z-10'
                    : 'absolute inset-1.5 opacity-0 pointer-events-none -z-10'
                }`}
                style={{
                  gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))`,
                  gridTemplateRows: `repeat(${rows}, minmax(0, 1fr))`,
                }}
              >
                {Array.from({ length: pageCount }, (_, idx) => pageStart + idx).map((slot) => {
                  const pos = gridPositions.find((p) => p.slot === slot);
                  const cam = pos?.camera_id
                    ? allCams.find((c) => c.id === pos.camera_id) ?? null
                    : null;
                  return (
                    <CameraCell
                      key={slot}
                      slot={slot}
                      camera={cam}
                      allCameras={allCams}
                      onRemove={() => removeFromSlot(slot)}
                      onDrop={(camId) => handleDrop(slot, camId)}
                      onDoubleClick={() => setFullscreenSlot(slot)}
                      onToggleFullscreen={() => setFullscreenSlot(slot)}
                      draggingCameraId={draggingCameraId}
                      isSelecting={selectingSlot === slot}
                      onToggleSelect={() =>
                        setSelectingSlot(selectingSlot === slot ? null : slot)
                      }
                      defaultProfile={currentGridSize <= 4 ? 'main' : 'sub'}
                      isPageActive={isPageActive && isActiveGridLayer}
                      isGridForeground={isPageActive && isActiveGridLayer}
                      isCompact={isCompact}
                      isUltraCompact={isUltraCompact}
                      isNano={isNano}
                    />
                  );
                })}
              </div>
            );
          })}
        </div>

        {/* Collapsible Camera Fleet Sidebar */}
        {!isFleetSidebarCollapsed && (
          <div className="w-64 flex-shrink-0 bg-zinc-900 border border-zinc-800 rounded-xl overflow-hidden flex flex-col shadow-2xl transition-all duration-300">
            <div className="py-2.5 px-3 flex items-center justify-between border-b border-zinc-800 bg-zinc-900/90">
              <h4 className="font-bold text-xs text-zinc-200 flex items-center gap-1.5">
                <Layers size={14} className="text-primary-400" />
                {selectedGroupId
                  ? `${groups.find((g) => g.id === selectedGroupId)?.group_name || 'Group'} Fleet`
                  : 'Camera Fleet'}
              </h4>
              <div className="flex items-center gap-1.5">
                <span className="bg-primary-950/60 border border-primary-800/60 text-primary-400 font-mono text-[10px] px-1.5 py-0.5 rounded">
                  {activeCams.length}
                </span>
                <button
                  type="button"
                  onClick={toggleFleetSidebar}
                  className="p-1 rounded text-zinc-400 hover:text-white hover:bg-zinc-800 transition-colors"
                  title="Minimize Fleet Panel"
                >
                  <X size={14} />
                </button>
              </div>
            </div>

            <div className="p-2 bg-zinc-950/60 border-b border-zinc-800/60 text-[11px] text-zinc-400">
              Drag to slot or click <span className="font-semibold text-primary-400">+</span> to assign
            </div>

            <div className="flex-1 overflow-y-auto divide-y divide-zinc-800/60">
              {activeCams.length === 0 ? (
                <div className="p-4 text-center text-xs text-zinc-500">
                  {selectedGroupId
                    ? 'No cameras in this group.'
                    : 'No cameras found. Add cameras from Cameras page.'}
                </div>
              ) : (
                activeCams.map((cam) => {
                  const isOnline = cam.status?.connection_status === 'connected';
                  const inGrid = gridPositions.some((p) => p.camera_id === cam.id);
                  return (
                    <div
                      key={cam.id}
                      draggable
                      onDragStart={(e) => {
                        e.dataTransfer.setData('text/plain', cam.id);
                        e.dataTransfer.setData('camera-id', cam.id);
                        e.dataTransfer.effectAllowed = 'copyMove';
                        (window as any).__draggingCameraId = cam.id;
                        setDraggingCameraId(cam.id);
                      }}
                      onDragEnd={() => {
                        (window as any).__draggingCameraId = null;
                        setDraggingCameraId(null);
                      }}
                      className={`flex items-center justify-between gap-2 px-3 py-2 cursor-grab active:cursor-grabbing hover:bg-zinc-800/70 transition-all ${
                        inGrid ? 'bg-primary-950/30 border-l-2 border-primary-500' : ''
                      }`}
                    >
                      <div className="flex items-center gap-2 min-w-0">
                        <div
                          className={`w-2 h-2 rounded-full flex-shrink-0 ${
                            isOnline
                              ? 'bg-emerald-500 shadow-[0_0_6px_rgba(16,185,129,0.8)]'
                              : 'bg-red-400'
                          }`}
                        />
                        <div className="min-w-0">
                          <p className="text-xs font-semibold text-zinc-200 truncate">
                            {cam.name}
                          </p>
                          <p className="text-[10px] text-zinc-500 font-mono truncate">
                            {cam.ip_address}
                          </p>
                        </div>
                      </div>

                      <button
                        type="button"
                        className={`p-1 rounded hover:bg-primary-600/30 hover:text-primary-300 transition-colors ${
                          inGrid ? 'text-primary-400' : 'text-zinc-500'
                        }`}
                        title={inGrid ? 'Already placed in grid' : 'Assign to next empty slot'}
                        onClick={() => assignToFirstEmptySlot(cam.id)}
                      >
                        {inGrid ? <Check size={13} /> : <Plus size={13} />}
                      </button>
                    </div>
                  );
                })
              )}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

interface CameraCellProps {
  slot: number;
  camera: CameraType | null;
  allCameras: CameraType[];
  onRemove: () => void;
  onDrop: (cameraId: string) => void;
  onDoubleClick?: () => void;
  onToggleFullscreen?: () => void;
  draggingCameraId?: string | null;
  isSelecting?: boolean;
  onToggleSelect?: () => void;
  isFullscreen?: boolean;
  isPageActive?: boolean;
  isGridForeground?: boolean;
  defaultProfile?: 'main' | 'sub';
  isCompact?: boolean;
  isUltraCompact?: boolean;
  isNano?: boolean;
}

function CameraCell({
  slot,
  camera,
  allCameras,
  onRemove,
  onDrop,
  onDoubleClick,
  onToggleFullscreen,
  draggingCameraId,
  isSelecting,
  onToggleSelect,
  isFullscreen,
  isPageActive = true,
  isGridForeground = true,
  defaultProfile = 'sub',
  isCompact = false,
  isUltraCompact = false,
  isNano = false,
}: CameraCellProps) {
  const cellRef = useRef<HTMLDivElement | null>(null);
  const [isDragOver, setIsDragOver] = useState(false);
  const [isVisible, setIsVisible] = useState(true);
  const [streamProfile, setStreamProfile] = useState<'main' | 'sub'>(defaultProfile);

  useEffect(() => {
    if (!isGridForeground || !cellRef.current) return;
    const observer = new IntersectionObserver(
      ([entry]) => {
        setIsVisible(entry.isIntersecting);
      },
      { rootMargin: '100px' }
    );
    observer.observe(cellRef.current);
    return () => observer.disconnect();
  }, [isGridForeground]);

  useEffect(() => {
    setStreamProfile(defaultProfile);
  }, [defaultProfile]);

  const handleDragOver = (e: React.DragEvent) => {
    e.preventDefault();
    e.dataTransfer.dropEffect = 'copy';
    if (!isDragOver) setIsDragOver(true);
  };

  const handleDragLeave = (e: React.DragEvent) => {
    e.preventDefault();
    setIsDragOver(false);
  };

  const handleDropEvent = (e: React.DragEvent) => {
    e.preventDefault();
    e.stopPropagation();
    setIsDragOver(false);

    const id =
      e.dataTransfer.getData('camera-id') ||
      e.dataTransfer.getData('text/plain') ||
      (window as any).__draggingCameraId ||
      draggingCameraId;

    if (id) {
      onDrop(id);
    }
  };

  const toggleProfile = useCallback(() => {
    setStreamProfile((p) => (p === 'main' ? 'sub' : 'main'));
  }, []);

  return (
    <div
      ref={cellRef}
      className={`camera-grid-cell relative rounded-lg border border-zinc-800/80 bg-zinc-900/80 overflow-hidden flex flex-col items-center justify-center transition-all w-full h-full min-w-0 min-h-0 ${
        isDragOver
          ? 'ring-2 ring-primary-500 bg-primary-950/40 border-primary-500 scale-[0.99]'
          : ''
      }`}
      onDragOver={handleDragOver}
      onDragEnter={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDropEvent}
      onDoubleClick={onDoubleClick}
    >
      {camera ? (
        <WebRtcPlayer
          cameraId={camera.id}
          cameraName={camera.name}
          ipAddress={camera.ip_address}
          rtspPort={camera.rtsp_port}
          streamProfile={streamProfile}
          isOnline={camera.status?.connection_status === 'connected'}
          isEnabled={camera.enabled}
          isActive={(isVisible && isGridForeground) || !!isFullscreen}
          isPageActive={isPageActive}
          onToggleProfile={toggleProfile}
          onToggleFullscreen={onToggleFullscreen}
          onRemove={onRemove}
          slotNumber={slot + 1}
          isCompact={isCompact}
          isUltraCompact={isUltraCompact}
          isNano={isNano}
        />
      ) : (
        <div
          className="absolute inset-0 flex flex-col items-center justify-center p-1 text-zinc-600 hover:text-zinc-300 hover:bg-zinc-800/40 transition-all cursor-pointer overflow-hidden select-none"
          onClick={onToggleSelect}
        >
          {isSelecting ? (
            <div
              className="w-full max-w-[200px] bg-zinc-900 p-2 rounded-lg shadow-2xl border border-zinc-700 z-30 text-left text-zinc-100"
              onClick={(e) => e.stopPropagation()}
            >
              <p className="text-[11px] font-semibold text-zinc-200 mb-1">
                Assign to Slot #{slot + 1}:
              </p>
              <div className="max-h-36 overflow-y-auto divide-y divide-zinc-800 text-xs">
                {allCameras.map((c) => (
                  <button
                    key={c.id}
                    className="w-full text-left py-1 px-1.5 hover:bg-primary-600/30 hover:text-primary-300 rounded truncate transition-colors text-zinc-300"
                    onClick={() => {
                      onDrop(c.id);
                      if (onToggleSelect) onToggleSelect();
                    }}
                  >
                    {c.name}
                  </button>
                ))}
              </div>
            </div>
          ) : (
            <>
              <div
                className={`${
                  isCompact ? 'w-5 h-5 mb-0.5' : 'w-8 h-8 mb-1'
                } rounded-full bg-zinc-800 flex items-center justify-center text-zinc-500`}
              >
                <Camera size={isCompact ? 12 : 16} strokeWidth={1.5} />
              </div>
              <p className={`${isCompact ? 'text-[10px]' : 'text-xs'} font-semibold text-zinc-400`}>
                Slot {slot + 1}
              </p>
              {!isCompact && (
                <p className="text-[10px] text-zinc-600 mt-0.5 text-center">
                  {isDragOver ? 'Drop camera here' : 'Drop camera or click'}
                </p>
              )}
            </>
          )}
        </div>
      )}
    </div>
  );
}
