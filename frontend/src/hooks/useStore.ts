import { create } from 'zustand';
import type { 
  Camera, 
  CameraGroup, 
  DashboardStats, 
  SystemResources, 
  GridPosition,
  GridSize,
  ConnectionStatus,
  StreamStatus,
} from '../types';

interface AppStore {
  // Cameras
  cameras: Camera[];
  setCameras: (cameras: Camera[]) => void;
  updateCameraStatus: (cameraId: string, status: ConnectionStatus, streamStatus: StreamStatus, error?: string | null) => void;
  addCamera: (camera: Camera) => void;
  removeCamera: (cameraId: string) => void;
  updateCamera: (camera: Camera) => void;

  // Groups
  groups: CameraGroup[];
  setGroups: (groups: CameraGroup[]) => void;
  addGroup: (group: CameraGroup) => void;
  removeGroup: (groupId: string) => void;
  updateGroup: (group: CameraGroup) => void;

  // Dashboard
  stats: DashboardStats | null;
  setStats: (stats: DashboardStats) => void;

  // System resources
  resources: SystemResources | null;
  setResources: (resources: SystemResources) => void;

  // Grid
  currentGridSize: GridSize;
  setGridSize: (size: GridSize) => void;
  gridPositions: GridPosition[];
  setGridPositions: (positions: GridPosition[]) => void;
  assignCameraToSlot: (slot: number, cameraId: string | null) => void;

  // UI state
  selectedGroupId: string | null;
  setSelectedGroupId: (id: string | null) => void;
  searchQuery: string;
  setSearchQuery: (q: string) => void;
  isSidebarCollapsed: boolean;
  toggleSidebar: () => void;
  setSidebarCollapsed: (collapsed: boolean) => void;
  isFleetSidebarCollapsed: boolean;
  toggleFleetSidebar: () => void;
}

const getInitialSidebarCollapsed = (): boolean => {
  try {
    return localStorage.getItem('rtsp_sidebar_collapsed') === 'true';
  } catch {
    return false;
  }
};

const getInitialFleetCollapsed = (): boolean => {
  try {
    return localStorage.getItem('rtsp_fleet_collapsed') === 'true';
  } catch {
    return false;
  }
};

export const useAppStore = create<AppStore>((set) => ({
  cameras: [],
  setCameras: (cameras: Camera[]) => set({ cameras }),
  updateCameraStatus: (cameraId: string, status: ConnectionStatus, streamStatus: StreamStatus, error?: string | null) =>
    set((state) => ({
      cameras: state.cameras.map((cam) => {
        if (cam.id !== cameraId) return cam;
        const currentStatus = cam.status ?? {
          connection_status: status,
          stream_status: streamStatus,
          last_connected_at: null,
          last_error: error ?? null,
          reconnect_count: 0,
          updated_at: new Date().toISOString(),
        };
        return {
          ...cam,
          status: {
            ...currentStatus,
            connection_status: status,
            stream_status: streamStatus,
            last_error: error !== undefined ? error : currentStatus.last_error,
            updated_at: new Date().toISOString(),
          },
        };
      }),
    })),
  addCamera: (camera: Camera) => set((state) => ({ cameras: [...state.cameras, camera] })),
  removeCamera: (cameraId: string) =>
    set((state) => ({
      cameras: state.cameras.filter((c: Camera) => c.id !== cameraId),
    })),
  updateCamera: (camera: Camera) =>
    set((state) => ({
      cameras: state.cameras.map((c: Camera) => (c.id === camera.id ? camera : c)),
    })),

  groups: [],
  setGroups: (groups: CameraGroup[]) => set({ groups }),
  addGroup: (group: CameraGroup) => set((state) => ({ groups: [...state.groups, group] })),
  removeGroup: (groupId: string) =>
    set((state) => ({
      groups: state.groups.filter((g: CameraGroup) => g.id !== groupId),
    })),
  updateGroup: (group: CameraGroup) =>
    set((state) => ({
      groups: state.groups.map((g: CameraGroup) => (g.id === group.id ? group : g)),
    })),

  stats: null,
  setStats: (stats: DashboardStats) => set({ stats }),

  resources: null,
  setResources: (resources: SystemResources) => set({ resources }),

  currentGridSize: 4,
  setGridSize: (size: GridSize) =>
    set((state) => {
      const seen = new Set<string>();
      const newPositions = Array.from({ length: size }, (_, i) => {
        const existing = state.gridPositions.find((p: GridPosition) => p.slot === i);
        let camId = existing ? existing.camera_id : null;
        if (camId && seen.has(camId)) {
          camId = null;
        }
        if (camId) seen.add(camId);
        return {
          slot: i,
          camera_id: camId,
        };
      });
      return {
        currentGridSize: size,
        gridPositions: newPositions,
      };
    }),
  gridPositions: Array.from({ length: 4 }, (_, i) => ({ slot: i, camera_id: null })),
  setGridPositions: (positions: GridPosition[]) =>
    set(() => {
      const seen = new Set<string>();
      const deduped = positions.map((p) => {
        if (p.camera_id && seen.has(p.camera_id)) {
          return { ...p, camera_id: null };
        }
        if (p.camera_id) seen.add(p.camera_id);
        return p;
      });
      return { gridPositions: deduped };
    }),
  assignCameraToSlot: (slot: number, cameraId: string | null) =>
    set((state) => {
      const cleared = cameraId
        ? state.gridPositions.map((p: GridPosition) =>
            p.camera_id === cameraId && p.slot !== slot ? { ...p, camera_id: null } : p
          )
        : state.gridPositions;
      const exists = cleared.some((p: GridPosition) => p.slot === slot);
      const updatedPositions = exists
        ? cleared.map((p: GridPosition) =>
            p.slot === slot ? { ...p, camera_id: cameraId } : p
          )
        : [...cleared, { slot, camera_id: cameraId }];
      return { gridPositions: updatedPositions };
    }),

  selectedGroupId: null,
  setSelectedGroupId: (id: string | null) => set({ selectedGroupId: id }),

  searchQuery: '',
  setSearchQuery: (q: string) => set({ searchQuery: q }),

  isSidebarCollapsed: getInitialSidebarCollapsed(),
  toggleSidebar: () =>
    set((state) => {
      const next = !state.isSidebarCollapsed;
      try {
        localStorage.setItem('rtsp_sidebar_collapsed', String(next));
      } catch {}
      return { isSidebarCollapsed: next };
    }),
  setSidebarCollapsed: (collapsed: boolean) => {
    try {
      localStorage.setItem('rtsp_sidebar_collapsed', String(collapsed));
    } catch {}
    set({ isSidebarCollapsed: collapsed });
  },

  isFleetSidebarCollapsed: getInitialFleetCollapsed(),
  toggleFleetSidebar: () =>
    set((state) => {
      const next = !state.isFleetSidebarCollapsed;
      try {
        localStorage.setItem('rtsp_fleet_collapsed', String(next));
      } catch {}
      return { isFleetSidebarCollapsed: next };
    }),
}));
