import axios from 'axios';
import type {
  Camera,
  CreateCameraRequest,
  UpdateCameraRequest,
  TestConnectionRequest,
  TestConnectionResult,
  CameraGroup,
  CreateGroupRequest,
  UpdateGroupRequest,
  DashboardStats,
  StreamInfo,
  StreamsDiagnostics,
  SystemHealth,
  SystemResources,
  ApiResponse,
  GridLayout,
  GridPosition,
  GridSize,
  BulkImportRequest,
  BulkImportResult,
} from '../types';

const api = axios.create({
  baseURL: '/api',
  timeout: 15000,
  headers: {
    'Content-Type': 'application/json',
  },
});

// Response interceptor for consistent error handling
api.interceptors.response.use(
  (response) => response,
  (error) => {
    const message =
      error.response?.data?.error ||
      error.response?.data?.message ||
      error.message ||
      'An error occurred';
    return Promise.reject(new Error(message));
  }
);

// =================== Camera API ===================

export const cameraApi = {
  list: async (): Promise<Camera[]> => {
    const { data } = await api.get<ApiResponse<Camera[]>>('/cameras');
    return data.data ?? [];
  },

  get: async (id: string): Promise<Camera> => {
    const { data } = await api.get<ApiResponse<Camera>>(`/cameras/${id}`);
    if (!data.data) throw new Error('Camera not found');
    return data.data;
  },

  create: async (req: CreateCameraRequest): Promise<Camera> => {
    const { data } = await api.post<ApiResponse<Camera>>('/cameras', req);
    if (!data.data) throw new Error('Failed to create camera');
    return data.data;
  },

  update: async (id: string, req: UpdateCameraRequest): Promise<Camera> => {
    const { data } = await api.put<ApiResponse<Camera>>(`/cameras/${id}`, req);
    if (!data.data) throw new Error('Failed to update camera');
    return data.data;
  },

  delete: async (id: string): Promise<void> => {
    await api.delete(`/cameras/${id}`);
  },

  test: async (id: string, req?: TestConnectionRequest): Promise<TestConnectionResult> => {
    const { data } = await api.post<ApiResponse<TestConnectionResult>>(
      `/cameras/${id}/test`,
      req
    );
    if (!data.data) throw new Error('Test failed');
    return data.data;
  },

  testUrl: async (req: TestConnectionRequest): Promise<TestConnectionResult> => {
    // Test without an existing camera ID
    const { data } = await api.post<ApiResponse<TestConnectionResult>>(
      '/cameras/test-url',
      req
    );
    return data.data ?? { success: false, latency_ms: null, error: 'No response', stream_info: null };
  },

  bulkCreate: async (req: BulkImportRequest): Promise<BulkImportResult> => {
    const { data } = await api.post<ApiResponse<BulkImportResult>>('/cameras/bulk', req);
    if (!data.data) throw new Error('Bulk import failed');
    return data.data;
  },

  connect: async (id: string): Promise<void> => {
    await api.post(`/cameras/${id}/connect`);
  },

  disconnect: async (id: string): Promise<void> => {
    await api.post(`/cameras/${id}/disconnect`);
  },

  getStatus: async (id: string) => {
    const { data } = await api.get(`/cameras/${id}/status`);
    return data.data;
  },
};

// =================== Group API ===================

export const groupApi = {
  list: async (): Promise<CameraGroup[]> => {
    const { data } = await api.get<ApiResponse<CameraGroup[]>>('/groups');
    return data.data ?? [];
  },

  create: async (req: CreateGroupRequest): Promise<CameraGroup> => {
    const { data } = await api.post<ApiResponse<CameraGroup>>('/groups', req);
    if (!data.data) throw new Error('Failed to create group');
    return data.data;
  },

  update: async (id: string, req: UpdateGroupRequest): Promise<CameraGroup> => {
    const { data } = await api.put<ApiResponse<CameraGroup>>(`/groups/${id}`, req);
    if (!data.data) throw new Error('Failed to update group');
    return data.data;
  },

  delete: async (id: string): Promise<void> => {
    await api.delete(`/groups/${id}`);
  },

  listCameras: async (id: string): Promise<Camera[]> => {
    const { data } = await api.get<ApiResponse<Camera[]>>(`/groups/${id}/cameras`);
    return data.data ?? [];
  },

  addCamera: async (groupId: string, cameraId: string): Promise<void> => {
    await api.post(`/groups/${groupId}/cameras`, { camera_id: cameraId });
  },
};

// =================== Stream API ===================

export const streamApi = {
  list: async (): Promise<StreamInfo[]> => {
    const { data } = await api.get<ApiResponse<StreamInfo[]>>('/streams');
    return data.data ?? [];
  },

  start: async (cameraId: string): Promise<void> => {
    await api.post(`/streams/${cameraId}/start`);
  },

  stop: async (cameraId: string): Promise<void> => {
    await api.post(`/streams/${cameraId}/stop`);
  },

  reconnect: async (cameraId: string): Promise<void> => {
    await api.post(`/streams/${cameraId}/reconnect`);
  },

  getStatus: async (cameraId: string): Promise<StreamInfo> => {
    const { data } = await api.get<ApiResponse<StreamInfo>>(`/streams/${cameraId}/status`);
    if (!data.data) throw new Error('Stream not found');
    return data.data;
  },

  diagnostics: async (): Promise<StreamsDiagnostics> => {
    const { data } = await api.get<ApiResponse<StreamsDiagnostics>>('/streams/diagnostics');
    if (!data.data) throw new Error('Failed to load stream diagnostics');
    return data.data;
  },
};

// =================== Dashboard API ===================

export const dashboardApi = {
  getStats: async (): Promise<DashboardStats> => {
    const { data } = await api.get<ApiResponse<DashboardStats>>('/dashboard/stats');
    return data.data ?? {
      total_cameras: 0,
      online_cameras: 0,
      offline_cameras: 0,
      connecting_cameras: 0,
      error_cameras: 0,
      disabled_cameras: 0,
      active_streams: 0,
      total_groups: 0,
    };
  },
};

// =================== System API ===================

export const systemApi = {
  health: async (): Promise<SystemHealth> => {
    const { data } = await api.get<ApiResponse<SystemHealth>>('/system/health');
    return data.data!;
  },

  resources: async (): Promise<SystemResources> => {
    const { data } = await api.get<ApiResponse<SystemResources>>('/system/resources');
    return data.data!;
  },
};

// =================== Layout API ===================

export const layoutApi = {
  getDefault: async (): Promise<GridLayout> => {
    const { data } = await api.get<ApiResponse<GridLayout>>('/layouts/default');
    if (!data.data) throw new Error('Failed to load grid layout');
    return data.data;
  },

  saveDefault: async (grid_size: GridSize, camera_positions: GridPosition[]): Promise<GridLayout> => {
    const { data } = await api.put<ApiResponse<GridLayout>>('/layouts/default', {
      grid_size,
      camera_positions,
    });
    if (!data.data) throw new Error('Failed to save grid layout');
    return data.data;
  },
};

export default api;
