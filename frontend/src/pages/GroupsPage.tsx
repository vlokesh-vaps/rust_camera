import { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Plus, Trash2, Edit2, FolderOpen, Camera, Loader2 } from 'lucide-react';
import toast from 'react-hot-toast';
import { groupApi, cameraApi } from '../services/api';
import type { CameraGroup } from '../types';
import StatusBadge from '../components/StatusBadge';

export default function GroupsPage() {
  const queryClient = useQueryClient();
  const [showForm, setShowForm] = useState(false);
  const [editGroup, setEditGroup] = useState<CameraGroup | null>(null);
  const [form, setForm] = useState({ group_name: '', description: '', color: '#f97316' });
  const [selectedGroup, setSelectedGroup] = useState<CameraGroup | null>(null);

  const { data: groups = [], isLoading } = useQuery({
    queryKey: ['groups'],
    queryFn: groupApi.list,
  });

  const { data: groupCameras = [], isLoading: loadingCameras } = useQuery({
    queryKey: ['group-cameras', selectedGroup?.id],
    queryFn: () => groupApi.listCameras(selectedGroup!.id),
    enabled: !!selectedGroup,
  });

  const { data: allCameras = [] } = useQuery({
    queryKey: ['cameras'],
    queryFn: cameraApi.list,
  });

  const createMutation = useMutation({
    mutationFn: groupApi.create,
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['groups'] });
      toast.success('Group created');
      setShowForm(false);
      setForm({ group_name: '', description: '', color: '#f97316' });
    },
    onError: (err: Error) => toast.error(err.message),
  });

  const updateMutation = useMutation({
    mutationFn: ({ id, req }: { id: string; req: any }) => groupApi.update(id, req),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['groups'] });
      toast.success('Group updated');
      setShowForm(false);
      setEditGroup(null);
    },
    onError: (err: Error) => toast.error(err.message),
  });

  const deleteMutation = useMutation({
    mutationFn: groupApi.delete,
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['groups'] });
      if (selectedGroup) setSelectedGroup(null);
      toast.success('Group deleted, cameras moved to ungrouped');
    },
    onError: (err: Error) => toast.error(err.message),
  });

  const addCameraMutation = useMutation({
    mutationFn: ({ groupId, cameraId }: { groupId: string; cameraId: string }) =>
      groupApi.addCamera(groupId, cameraId),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['group-cameras'] });
      queryClient.invalidateQueries({ queryKey: ['cameras'] });
      toast.success('Camera added to group');
    },
    onError: (err: Error) => toast.error(err.message),
  });

  const openCreate = () => { setEditGroup(null); setForm({ group_name: '', description: '', color: '#f97316' }); setShowForm(true); };
  const openEdit = (g: CameraGroup) => { setEditGroup(g); setForm({ group_name: g.group_name, description: g.description ?? '', color: g.color ?? '#f97316' }); setShowForm(true); };

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (!form.group_name.trim()) return;
    if (editGroup) {
      updateMutation.mutate({ id: editGroup.id, req: form });
    } else {
      createMutation.mutate(form);
    }
  };

  const ungroupedCameras = allCameras.filter((c) => !c.group_id);

  return (
    <div className="p-6 space-y-5">
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-2xl font-bold text-surface-900">Camera Groups</h2>
          <p className="text-surface-500 text-sm mt-0.5">{groups.length} groups configured</p>
        </div>
        <button className="btn-primary" onClick={openCreate}>
          <Plus size={16} /> New Group
        </button>
      </div>

      <div className="grid grid-cols-1 lg:grid-cols-3 gap-5">
        {/* Groups list */}
        <div className="space-y-3">
          <h3 className="font-semibold text-surface-700 text-sm uppercase tracking-wide">Groups</h3>
          {isLoading ? (
            <div className="flex justify-center py-8"><Loader2 className="animate-spin text-primary-500" /></div>
          ) : (
            <>
              {groups.map((group) => {
                const count = allCameras.filter((c) => c.group_id === group.id).length;
                return (
                  <div
                    key={group.id}
                    onClick={() => setSelectedGroup(group)}
                    className={`card p-4 cursor-pointer transition-all ${
                      selectedGroup?.id === group.id ? 'border-primary-400 shadow-card-hover' : 'hover:shadow-card-hover'
                    }`}
                  >
                    <div className="flex items-center gap-3">
                      <div
                        className="w-10 h-10 rounded-lg flex items-center justify-center flex-shrink-0"
                        style={{ backgroundColor: `${group.color}20` }}
                      >
                        <FolderOpen size={18} style={{ color: group.color ?? '#f97316' }} />
                      </div>
                      <div className="flex-1 min-w-0">
                        <p className="font-semibold text-surface-900 truncate">{group.group_name}</p>
                        <p className="text-xs text-surface-400">{count} camera{count !== 1 ? 's' : ''}</p>
                      </div>
                      <div className="flex items-center gap-1">
                        <button className="btn-ghost btn-icon btn-sm" onClick={(e) => { e.stopPropagation(); openEdit(group); }}>
                          <Edit2 size={13} />
                        </button>
                        <button
                          className="btn-ghost btn-icon btn-sm text-red-500"
                          onClick={(e) => { e.stopPropagation(); if (confirm(`Delete "${group.group_name}"?`)) deleteMutation.mutate(group.id); }}
                        >
                          <Trash2 size={13} />
                        </button>
                      </div>
                    </div>
                    {group.description && (
                      <p className="text-xs text-surface-500 mt-2 ml-13">{group.description}</p>
                    )}
                  </div>
                );
              })}

              {/* Ungrouped */}
              <div
                onClick={() => setSelectedGroup(null)}
                className={`card p-4 cursor-pointer transition-all ${
                  selectedGroup === null ? 'border-surface-300 shadow-card-hover' : 'hover:shadow-card-hover'
                }`}
              >
                <div className="flex items-center gap-3">
                  <div className="w-10 h-10 bg-surface-100 rounded-lg flex items-center justify-center">
                    <Camera size={18} className="text-surface-400" />
                  </div>
                  <div>
                    <p className="font-semibold text-surface-700">Ungrouped</p>
                    <p className="text-xs text-surface-400">{ungroupedCameras.length} camera{ungroupedCameras.length !== 1 ? 's' : ''}</p>
                  </div>
                </div>
              </div>
            </>
          )}
        </div>

        {/* Group cameras */}
        <div className="lg:col-span-2 card">
          <div className="card-header">
            <h3 className="font-semibold text-surface-900">
              {selectedGroup ? `${selectedGroup.group_name} — Cameras` : 'Ungrouped Cameras'}
            </h3>
            {selectedGroup && (
              <select
                className="select text-xs w-48"
                onChange={(e) => { if (e.target.value) addCameraMutation.mutate({ groupId: selectedGroup.id, cameraId: e.target.value }); e.target.value = ''; }}
                defaultValue=""
              >
                <option value="" disabled>Add camera to group...</option>
                {allCameras.filter((c) => c.group_id !== selectedGroup.id).map((c) => (
                  <option key={c.id} value={c.id}>{c.name}</option>
                ))}
              </select>
            )}
          </div>
          <div className="p-4">
            {loadingCameras ? (
              <div className="flex justify-center py-8"><Loader2 className="animate-spin text-primary-500" /></div>
            ) : (
              <div className="space-y-2">
                {(selectedGroup ? groupCameras : ungroupedCameras).map((cam) => (
                  <div key={cam.id} className="flex items-center gap-3 p-3 rounded-lg hover:bg-surface-50 transition-colors">
                    <Camera size={16} className="text-surface-400 flex-shrink-0" />
                    <div className="flex-1 min-w-0">
                      <p className="font-medium text-surface-900 truncate">{cam.name}</p>
                      <p className="text-xs text-surface-400 font-mono">{cam.ip_address}</p>
                    </div>
                    <StatusBadge status={cam.status?.connection_status ?? 'disconnected'} />
                  </div>
                ))}
                {(selectedGroup ? groupCameras : ungroupedCameras).length === 0 && (
                  <div className="text-center py-8 text-surface-400 text-sm">
                    No cameras in this group
                  </div>
                )}
              </div>
            )}
          </div>
        </div>
      </div>

      {/* Group form modal */}
      {showForm && (
        <div className="modal-overlay" onClick={(e) => e.target === e.currentTarget && setShowForm(false)}>
          <div className="modal-box max-w-md">
            <div className="modal-header">
              <h3 className="font-semibold">{editGroup ? 'Edit Group' : 'New Group'}</h3>
              <button className="btn-ghost btn-icon" onClick={() => setShowForm(false)}>✕</button>
            </div>
            <form onSubmit={handleSubmit}>
              <div className="modal-body">
                <div className="form-group">
                  <label className="label">Group Name *</label>
                  <input className="input" value={form.group_name} onChange={(e) => setForm((f) => ({ ...f, group_name: e.target.value }))} placeholder="Entrance Cameras" required />
                </div>
                <div className="form-group">
                  <label className="label">Description</label>
                  <input className="input" value={form.description} onChange={(e) => setForm((f) => ({ ...f, description: e.target.value }))} placeholder="Optional description" />
                </div>
                <div className="form-group">
                  <label className="label">Color</label>
                  <div className="flex items-center gap-3">
                    <input type="color" className="w-10 h-10 rounded cursor-pointer border border-surface-200" value={form.color} onChange={(e) => setForm((f) => ({ ...f, color: e.target.value }))} />
                    <span className="text-sm text-surface-600 font-mono">{form.color}</span>
                  </div>
                </div>
              </div>
              <div className="modal-footer">
                <button type="button" className="btn-secondary" onClick={() => setShowForm(false)}>Cancel</button>
                <button type="submit" className="btn-primary" disabled={createMutation.isPending || updateMutation.isPending}>
                  {(createMutation.isPending || updateMutation.isPending) && <Loader2 size={14} className="animate-spin" />}
                  {editGroup ? 'Save' : 'Create Group'}
                </button>
              </div>
            </form>
          </div>
        </div>
      )}
    </div>
  );
}
