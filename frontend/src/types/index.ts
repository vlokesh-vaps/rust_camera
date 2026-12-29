// Camera types

export type ConnectionStatus = 
  | 'disconnected' 
  | 'connecting' 
  | 'connected' 
  | 'reconnecting' 
  | 'failed' 
  | 'disabled';

export type StreamStatus = 
  | 'stopped' 
  | 'starting' 
  | 'streaming' 
  | 'error' 
  | 'buffering';

export interface CameraStatusInfo {
  connection_status: ConnectionStatus;
  stream_status: StreamStatus;
  last_connected_at: string | null;
  last_error: string | null;
  reconnect_count: number;
  updated_at: string;
}

export interface Camera {
  id: string;
  name: string;
  ip_address: string;
  rtsp_port: number;
  rtsp_url: string;
  username: string | null;
  has_password: boolean;
  group_id: string | null;
  group_name: string | null;
  transport_protocol: 'tcp' | 'udp';
  main_stream_url: string | null;
  sub_stream_url: string | null;
  location: string | null;
  description: string | null;
  enabled: boolean;
  nvr_id?: string | null;
  nvr_vendor?: string | null;
  nvr_model?: string | null;
  channel_number?: number | null;
  status: CameraStatusInfo | null;
  created_at: string;
  updated_at: string;
}

export interface CreateCameraRequest {
  name: string;
  ip_address: string;
  rtsp_port?: number;
  rtsp_url: string;
  username?: string;
  password?: string;
  group_id?: string;
  transport_protocol?: 'tcp' | 'udp';
  main_stream_url?: string;
  sub_stream_url?: string;
  location?: string;
  description?: string;
  enabled?: boolean;
}

export interface UpdateCameraRequest extends Partial<CreateCameraRequest> {}

export interface TestConnectionRequest {
  rtsp_url: string;
  username?: string;
  password?: string;
  transport?: string;
  timeout?: number;
}

export interface BulkCameraInput {
  name: string;
  ip_address: string;
  rtsp_port?: number;
  rtsp_url: string;
  username?: string;
  password?: string;
  transport_protocol?: 'tcp' | 'udp';
  main_stream_url?: string;
  sub_stream_url?: string;
  group_name?: string;
  location?: string;
  description?: string;
  enabled?: boolean;
}

export interface BulkImportRequest {
  cameras: BulkCameraInput[];
  overwrite_existing?: boolean;
}

export interface BulkRowError {
  row: number;
  name: string;
  error: string;
}

export interface BulkImportResult {
  total: number;
  imported: number;
  updated: number;
  skipped: number;
  errors: BulkRowError[];
  imported_camera_ids: string[];
}

export interface TestConnectionResult {
  success: boolean;
  latency_ms: number | null;
  error: string | null;
  stream_info: {
    codec: string | null;
    resolution: string | null;
    frame_rate: number | null;
    authenticated: boolean;
  } | null;
}

export interface CameraGroup {
  id: string;
  group_name: string;
  description: string | null;
  color: string | null;
  created_at: string;
  updated_at: string;
}

export interface CreateGroupRequest {
  group_name: string;
  description?: string;
  color?: string;
}

export interface UpdateGroupRequest {
  group_name?: string;
  description?: string;
  color?: string;
}

export interface StreamInfo {
  camera_id: string;
  camera_name: string;
  stream_status: StreamStatus;
  connection_status: ConnectionStatus;
  is_active: boolean;
  frame_rate: number | null;
  bitrate_kbps: number | null;
  resolution: string | null;
  codec: string | null;
  uptime_seconds: number | null;
  dropped_frames: number | null;
}

export interface CameraStreamDiagnostic {
  camera_id: string;
  camera_name: string;
  is_ready: boolean;
  main_ready: boolean;
  sub_ready: boolean;
  main_error: string | null;
  sub_error: string | null;
  has_sub_stream: boolean;
  main_source_active: boolean;
  sub_source_active: boolean;
  main_codec: string | null;
  sub_codec: string | null;
  main_resolution: string | null;
  sub_resolution: string | null;
  main_fps: number | null;
  sub_fps: number | null;
  main_bitrate_kbps: number;
  sub_bitrate_kbps: number;
  substream_target_ok: boolean | null;
  substream_validation_note: string | null;
  active_readers: number;
}

export interface StreamsDiagnostics {
  cpu_usage_percent: number;
  memory_total_mb: number;
  memory_used_mb: number;
  memory_usage_percent: number;
  active_workers: number;
  active_streaming_cameras: number;
  active_rtsp_sources: number;
  main_rtsp_sources: number;
  sub_rtsp_sources: number;
  transcode_sources: number;
  active_rtsp_sessions: number;
  active_webrtc_sessions: number;
  active_ffmpeg_processes: number;
  h265_camera_count: number;
  h264_camera_count: number;
  substream_compliant_count: number;
  cameras: CameraStreamDiagnostic[];
}

export interface DashboardStats {
  total_cameras: number;
  online_cameras: number;
  offline_cameras: number;
  connecting_cameras: number;
  error_cameras: number;
  disabled_cameras: number;
  active_streams: number;
  total_groups: number;
}

export interface SystemHealth {
  status: string;
  uptime_seconds: number;
  database_ok: boolean;
  version: string;
}

export interface SystemResources {
  cpu_usage_percent: number;
  memory_total_mb: number;
  memory_used_mb: number;
  memory_usage_percent: number;
  network_rx_bytes: number;
  network_tx_bytes: number;
  active_streams: number;
  total_cameras: number;
}

export interface ApiResponse<T> {
  success: boolean;
  data?: T;
  error?: string;
  message?: string;
}

// Grid layout
export type GridSize = 1 | 4 | 9 | 16 | 25 | 32 | 36 | 48 | 64 | 80 | 100 | 128;

export interface GridPosition {
  slot: number;
  camera_id: string | null;
}

export interface GridLayout {
  id: string;
  name: string;
  grid_size: GridSize;
  camera_positions: GridPosition[];
  is_default: boolean;
}

// WebSocket message types
export type WsMessage =
  | {
      type: 'CameraStatusUpdate';
      payload: {
        camera_id: string;
        status: ConnectionStatus;
        stream_status: StreamStatus;
        error: string | null;
      };
    }
  | { type: 'DashboardStats'; payload: DashboardStats }
  | { type: 'SystemResources'; payload: SystemResources }
  | { type: 'CameraAdded'; payload: { camera_id: string } }
  | { type: 'CameraRemoved'; payload: { camera_id: string } }
  | { type: 'StreamStarted'; payload: { camera_id: string } }
  | { type: 'StreamStopped'; payload: { camera_id: string } }
  | { type: 'NvrStatusUpdate'; payload: { nvr_id: string; status: string; error: string | null } }
  | { type: 'NvrAdded'; payload: { nvr_id: string } }
  | { type: 'NvrRemoved'; payload: { nvr_id: string } }
  | {
      type: 'ChannelStatusUpdate';
      payload: {
        channel_id: string;
        nvr_id: string;
        camera_id: string;
        status: string;
        error: string | null;
      };
    }
  | { type: 'Ping' }
  | { type: 'Pong' };

// NVR types
export type NvrVendor = 'panasonic' | 'hikvision' | 'cpplus' | 'generic_rtsp' | 'hls';

export interface NvrProfile {
  vendor: NvrVendor;
  model: string;
  description: string;
  default_port: number;
  channel_start_index: number;
  main_url_template: string;
  sub_url_template: string | null;
  supported_models: string[];
  notes: string;
}

export interface NvrDevice {
  id: string;
  vendor: NvrVendor;
  model: string | null;
  name: string;
  ip_address: string;
  rtsp_port: number;
  username: string | null;
  has_password: boolean;
  channel_count: number;
  channel_start_index: number;
  main_url_template: string | null;
  sub_url_template: string | null;
  transport_protocol: 'tcp' | 'udp';
  connection_status: string;
  last_error: string | null;
  last_connected_at: string | null;
  active_channels: number;
  created_at: string;
  updated_at: string;
}

export interface CreateNvrRequest {
  vendor: NvrVendor;
  model?: string;
  name: string;
  ip_address: string;
  rtsp_port?: number;
  username?: string;
  password?: string;
  channel_count?: number;
  channel_start_index?: number;
  main_url_template?: string;
  sub_url_template?: string;
  transport_protocol?: 'tcp' | 'udp';
  auto_create_channels?: boolean;
}

export interface UpdateNvrRequest extends Partial<CreateNvrRequest> {}

export interface TestNvrConfigRequest {
  vendor: NvrVendor;
  model?: string;
  ip_address: string;
  rtsp_port?: number;
  username?: string;
  password?: string;
  channel_number?: number;
  channel_start_index?: number;
  main_url_template?: string;
  sub_url_template?: string;
  transport_protocol?: 'tcp' | 'udp';
}

export interface NvrTestResult {
  success: boolean;
  tcp_reachable: boolean;
  rtsp_authenticated: boolean;
  latency_ms: number | null;
  tested_url: string;
  error: string | null;
}

export interface NvrChannel {
  id: string;
  nvr_id: string;
  camera_id: string;
  nvr_name: string | null;
  vendor: string | null;
  model: string | null;
  channel_number: number;
  camera_name: string;
  main_stream_url: string;
  sub_stream_url: string | null;
  codec: string | null;
  resolution: string | null;
  fps: number | null;
  enabled: boolean;
  connection_status: string;
  group_id: string | null;
  created_at: string;
  updated_at: string;
}

export interface CreateChannelRequest {
  channel_number: number;
  camera_name?: string;
  main_stream_url?: string;
  sub_stream_url?: string;
  group_id?: string;
  enabled?: boolean;
}

export interface UpdateChannelRequest {
  channel_number?: number;
  camera_name?: string;
  main_stream_url?: string;
  sub_stream_url?: string;
  group_id?: string;
  enabled?: boolean;
}

export interface DuplicateStreamGroup {
  normalized_url: string;
  count: number;
  channels: {
    channel_id: string;
    nvr_id: string;
    camera_id: string;
    camera_name: string;
    channel_number: number;
  }[];
}
