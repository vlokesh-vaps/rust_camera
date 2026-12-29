import React, { useState, useRef } from 'react';
import { X, Upload, FileSpreadsheet, Download, CheckCircle2, AlertTriangle, AlertCircle, RefreshCw } from 'lucide-react';
import * as XLSX from 'xlsx';
import toast from 'react-hot-toast';
import { cameraApi } from '../services/api';
import type { BulkCameraInput, BulkImportResult } from '../types';

interface CameraImportModalProps {
  onClose: () => void;
  onSuccess: () => void;
}

interface ParsedRow {
  rowNum: number;
  selected: boolean;
  valid: boolean;
  error?: string;
  camera: BulkCameraInput;
}

export default function CameraImportModal({ onClose, onSuccess }: CameraImportModalProps) {
  const [file, setFile] = useState<File | null>(null);
  const [parsedRows, setParsedRows] = useState<ParsedRow[]>([]);
  const [overwriteExisting, setOverwriteExisting] = useState<boolean>(false);
  const [isSubmitting, setIsSubmitting] = useState<boolean>(false);
  const [importResult, setImportResult] = useState<BulkImportResult | null>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);

  // Normalize column names regardless of casing, spaces, or asterisk markers
  const normalizeKey = (key: string): string => {
    return key.toLowerCase().replace(/[^a-z0-9]/g, '');
  };

  const handleFileChange = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const selectedFile = e.target.files?.[0];
    if (selectedFile) {
      processFile(selectedFile);
    }
  };

  const handleDrop = (e: React.DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    if (e.dataTransfer.files && e.dataTransfer.files[0]) {
      processFile(e.dataTransfer.files[0]);
    }
  };

  const processFile = async (fileObj: File) => {
    setFile(fileObj);
    setImportResult(null);

    try {
      const buffer = await fileObj.arrayBuffer();
      const workbook = XLSX.read(buffer, { type: 'array' });
      const firstSheetName = workbook.SheetNames[0];
      const worksheet = workbook.Sheets[firstSheetName];
      const rawJson = XLSX.utils.sheet_to_json<Record<string, any>>(worksheet, { defval: '' });

      if (rawJson.length === 0) {
        toast.error('The selected file has no data rows.');
        setParsedRows([]);
        return;
      }

      const rows: ParsedRow[] = rawJson.map((row, index) => {
        // Map common column aliases
        const normalizedRow: Record<string, any> = {};
        for (const [k, v] of Object.entries(row)) {
          normalizedRow[normalizeKey(k)] = typeof v === 'string' ? v.trim() : v;
        }

        const name =
          normalizedRow['cameraname'] ||
          normalizedRow['name'] ||
          normalizedRow['camera'] ||
          `Camera-${index + 1}`;

        const ip =
          normalizedRow['ipaddress'] ||
          normalizedRow['ip'] ||
          normalizedRow['host'] ||
          '';

        const portRaw = normalizedRow['rtspport'] || normalizedRow['port'];
        const port = portRaw ? parseInt(String(portRaw), 10) : 554;

        let rtspUrl =
          normalizedRow['rtspstreamurl'] ||
          normalizedRow['rtspurl'] ||
          normalizedRow['url'] ||
          normalizedRow['streamurl'] ||
          '';

        const hasSupportedScheme = (u: string) => {
          const lower = u.toLowerCase();
          return (
            lower.startsWith('rtsp://') ||
            lower.startsWith('rtsps://') ||
            lower.startsWith('http://') ||
            lower.startsWith('https://')
          );
        };

        // Auto-construct standard RTSP URL if only path is provided or URL is blank
        if (ip && !rtspUrl) {
          rtspUrl = `rtsp://${ip}:${port}/1/1`;
        } else if (rtspUrl && !hasSupportedScheme(rtspUrl) && ip) {
          rtspUrl = `rtsp://${ip}:${port}${rtspUrl.startsWith('/') ? '' : '/'}${rtspUrl}`;
        }

        const username = normalizedRow['username'] || normalizedRow['user'] || undefined;
        const password = normalizedRow['password'] || normalizedRow['pass'] || normalizedRow['pwd'] || undefined;
        const transportRaw = String(normalizedRow['transportprotocol'] || normalizedRow['transport'] || 'tcp').toLowerCase();
        const transport: 'tcp' | 'udp' = transportRaw === 'udp' ? 'udp' : 'tcp';

        const mainStream = normalizedRow['mainstreamurl'] || normalizedRow['mainurl'] || rtspUrl;
        const subStream = normalizedRow['substreamurl'] || normalizedRow['suburl'] || undefined;
        const groupName = normalizedRow['groupname'] || normalizedRow['group'] || undefined;
        const location = normalizedRow['location'] || undefined;
        const description = normalizedRow['description'] || undefined;

        const enabledRaw = normalizedRow['enabled'];
        const enabled = enabledRaw === '' || enabledRaw === undefined ? true : String(enabledRaw).toLowerCase() !== 'false' && String(enabledRaw) !== '0';

        // Validation
        let valid = true;
        let error = '';

        if (!name) {
          valid = false;
          error = 'Missing camera name';
        } else if (!ip) {
          valid = false;
          error = 'Missing IP address';
        } else if (!hasSupportedScheme(rtspUrl)) {
          valid = false;
          error = 'Invalid URL (must start with rtsp://, rtsps://, http://, or https://)';
        } else if (isNaN(port) || port < 1 || port > 65535) {
          valid = false;
          error = 'Invalid port (must be 1-65535)';
        }

        return {
          rowNum: index + 2, // Excel 1-based header is row 1
          selected: valid,
          valid,
          error,
          camera: {
            name: String(name),
            ip_address: String(ip),
            rtsp_port: isNaN(port) ? 554 : port,
            rtsp_url: rtspUrl,
            username: username ? String(username) : undefined,
            password: password ? String(password) : undefined,
            transport_protocol: transport,
            main_stream_url: mainStream ? String(mainStream) : undefined,
            sub_stream_url: subStream ? String(subStream) : undefined,
            group_name: groupName ? String(groupName) : undefined,
            location: location ? String(location) : undefined,
            description: description ? String(description) : undefined,
            enabled,
          },
        };
      });

      setParsedRows(rows);
      toast.success(`Parsed ${rows.length} rows from ${fileObj.name}`);
    } catch (err: any) {
      toast.error(`Failed to parse file: ${err.message || 'Unknown error'}`);
      setParsedRows([]);
    }
  };

  const toggleRow = (index: number) => {
    setParsedRows((prev) =>
      prev.map((r, i) => (i === index ? { ...r, selected: !r.selected } : r))
    );
  };

  const toggleAll = (select: boolean) => {
    setParsedRows((prev) =>
      prev.map((r) => (r.valid ? { ...r, selected: select } : r))
    );
  };

  const selectedCount = parsedRows.filter((r) => r.selected).length;
  const validCount = parsedRows.filter((r) => r.valid).length;

  const handleSubmit = async () => {
    const selectedCameras = parsedRows
      .filter((r) => r.selected && r.valid)
      .map((r) => r.camera);

    if (selectedCameras.length === 0) {
      toast.error('No valid cameras selected for import.');
      return;
    }

    setIsSubmitting(true);
    try {
      const result = await cameraApi.bulkCreate({
        cameras: selectedCameras,
        overwrite_existing: overwriteExisting,
      });

      setImportResult(result);
      if (result.errors.length === 0) {
        toast.success(`Successfully imported ${result.imported} cameras (${result.updated} updated)!`);
        onSuccess();
      } else {
        toast((t) => (
          <span>
            Import finished with {result.errors.length} warnings. See details.
          </span>
        ), { icon: '⚠️' });
        onSuccess();
      }
    } catch (err: any) {
      toast.error(`Import failed: ${err.message || 'Server error'}`);
    } finally {
      setIsSubmitting(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center p-4 bg-black/70 backdrop-blur-sm">
      <div className="flex flex-col w-full max-w-5xl max-h-[90vh] bg-surface-900 border border-surface-700 rounded-xl shadow-2xl overflow-hidden">
        {/* Header */}
        <div className="flex items-center justify-between px-6 py-4 border-b border-surface-800 bg-surface-850">
          <div className="flex items-center gap-3">
            <div className="p-2 rounded-lg bg-primary-500/10 text-primary-400">
              <FileSpreadsheet size={22} />
            </div>
            <div>
              <h2 className="text-lg font-semibold text-surface-100">Batch Import Cameras</h2>
              <p className="text-xs text-surface-400">Upload Excel (.xlsx) or CSV list of IP cameras</p>
            </div>
          </div>
          <button
            onClick={onClose}
            className="p-1.5 rounded-lg text-surface-400 hover:text-surface-200 hover:bg-surface-800 transition-colors"
          >
            <X size={18} />
          </button>
        </div>

        {/* Content */}
        <div className="flex-1 p-6 overflow-y-auto space-y-5">
          {/* Template Download Banner */}
          <div className="flex flex-wrap items-center justify-between gap-4 p-4 rounded-xl border border-primary-500/20 bg-primary-950/20">
            <div className="space-y-1">
              <span className="text-xs font-semibold uppercase tracking-wider text-primary-400">Download Template</span>
              <p className="text-xs text-surface-300">
                Use the sample template with pre-configured headers, instructions, and RTSP URL formats:
              </p>
            </div>
            <div className="flex gap-2">
              <a
                href="/sample_camera_list.xlsx"
                download="sample_camera_list.xlsx"
                className="flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium text-surface-100 bg-surface-800 hover:bg-surface-750 border border-surface-700 rounded-lg transition-colors"
              >
                <Download size={14} className="text-emerald-400" />
                <span>Excel (.xlsx)</span>
              </a>
              <a
                href="/sample_camera_list.csv"
                download="sample_camera_list.csv"
                className="flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium text-surface-100 bg-surface-800 hover:bg-surface-750 border border-surface-700 rounded-lg transition-colors"
              >
                <Download size={14} className="text-blue-400" />
                <span>CSV Template</span>
              </a>
            </div>
          </div>

          {/* File Upload Drop Zone */}
          {!file ? (
            <div
              onDragOver={(e) => e.preventDefault()}
              onDrop={handleDrop}
              onClick={() => fileInputRef.current?.click()}
              className="flex flex-col items-center justify-center p-8 border-2 border-dashed border-surface-700 hover:border-primary-500/50 rounded-xl bg-surface-850/50 hover:bg-surface-850 cursor-pointer transition-colors text-center group"
            >
              <input
                ref={fileInputRef}
                type="file"
                accept=".xlsx, .xls, .csv"
                onChange={handleFileChange}
                className="hidden"
              />
              <div className="p-3 mb-3 rounded-full bg-surface-800 group-hover:bg-primary-500/20 text-surface-400 group-hover:text-primary-400 transition-colors">
                <Upload size={28} />
              </div>
              <p className="text-sm font-medium text-surface-200">
                Click to browse or drag and drop your spreadsheet here
              </p>
              <p className="text-xs text-surface-400 mt-1">
                Supports Microsoft Excel (.xlsx, .xls) and Comma-Separated Values (.csv)
              </p>
            </div>
          ) : (
            <div className="flex items-center justify-between p-3.5 rounded-xl border border-surface-700 bg-surface-850">
              <div className="flex items-center gap-3">
                <FileSpreadsheet size={24} className="text-emerald-400" />
                <div>
                  <p className="text-sm font-medium text-surface-200">{file.name}</p>
                  <p className="text-xs text-surface-400">
                    {(file.size / 1024).toFixed(1)} KB &bull; {parsedRows.length} rows detected
                  </p>
                </div>
              </div>
              <button
                onClick={() => {
                  setFile(null);
                  setParsedRows([]);
                  setImportResult(null);
                }}
                className="text-xs text-primary-400 hover:text-primary-300 font-medium px-3 py-1.5 rounded-lg hover:bg-surface-800 transition-colors"
              >
                Change File
              </button>
            </div>
          )}

          {/* Summary of Parsed Rows */}
          {parsedRows.length > 0 && !importResult && (
            <div className="space-y-3">
              <div className="flex flex-wrap items-center justify-between gap-3 text-xs">
                <div className="flex items-center gap-3">
                  <span className="text-surface-300">
                    Selected: <strong className="text-surface-100">{selectedCount}</strong> / {validCount} valid ({parsedRows.length} total)
                  </span>
                  <div className="flex gap-2">
                    <button
                      onClick={() => toggleAll(true)}
                      className="text-primary-400 hover:underline font-medium"
                    >
                      Select All Valid
                    </button>
                    <span className="text-surface-600">&bull;</span>
                    <button
                      onClick={() => toggleAll(false)}
                      className="text-surface-400 hover:underline"
                    >
                      Deselect All
                    </button>
                  </div>
                </div>

                <label className="flex items-center gap-2 cursor-pointer select-none text-surface-300 hover:text-surface-100">
                  <input
                    type="checkbox"
                    checked={overwriteExisting}
                    onChange={(e) => setOverwriteExisting(e.target.checked)}
                    className="rounded border-surface-600 bg-surface-800 text-primary-600 focus:ring-primary-500"
                  />
                  <span>Overwrite existing cameras if name or IP matches</span>
                </label>
              </div>

              {/* Table Preview */}
              <div className="border border-surface-800 rounded-lg overflow-x-auto max-h-72">
                <table className="w-full text-left text-xs">
                  <thead className="bg-surface-850 text-surface-300 sticky top-0 z-10 border-b border-surface-800">
                    <tr>
                      <th className="py-2.5 px-3 w-10 text-center">
                        <input
                          type="checkbox"
                          checked={selectedCount > 0 && selectedCount === validCount}
                          onChange={(e) => toggleAll(e.target.checked)}
                          className="rounded border-surface-600 bg-surface-800 text-primary-600"
                        />
                      </th>
                      <th className="py-2.5 px-3">Status</th>
                      <th className="py-2.5 px-3">Camera Name</th>
                      <th className="py-2.5 px-3">IP Address</th>
                      <th className="py-2.5 px-3">Port</th>
                      <th className="py-2.5 px-3">RTSP Stream URL</th>
                      <th className="py-2.5 px-3">User</th>
                      <th className="py-2.5 px-3">Transport</th>
                      <th className="py-2.5 px-3">Group</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-surface-800/60 font-mono text-[11px]">
                    {parsedRows.map((row, idx) => (
                      <tr
                        key={idx}
                        className={`hover:bg-surface-850/60 transition-colors ${
                          !row.valid ? 'bg-red-950/10 text-surface-400' : 'text-surface-200'
                        }`}
                      >
                        <td className="py-2 px-3 text-center">
                          <input
                            type="checkbox"
                            checked={row.selected}
                            disabled={!row.valid}
                            onChange={() => toggleRow(idx)}
                            className="rounded border-surface-600 bg-surface-800 text-primary-600 disabled:opacity-30"
                          />
                        </td>
                        <td className="py-2 px-3">
                          {row.valid ? (
                            <span className="inline-flex items-center gap-1 text-[10px] text-emerald-400 bg-emerald-500/10 px-1.5 py-0.5 rounded font-sans">
                              <CheckCircle2 size={11} /> Ready
                            </span>
                          ) : (
                            <span
                              title={row.error}
                              className="inline-flex items-center gap-1 text-[10px] text-rose-400 bg-rose-500/10 px-1.5 py-0.5 rounded font-sans cursor-help"
                            >
                              <AlertCircle size={11} /> {row.error}
                            </span>
                          )}
                        </td>
                        <td className="py-2 px-3 font-sans font-medium text-surface-100">{row.camera.name}</td>
                        <td className="py-2 px-3">{row.camera.ip_address}</td>
                        <td className="py-2 px-3 text-surface-400">{row.camera.rtsp_port}</td>
                        <td className="py-2 px-3 truncate max-w-xs" title={row.camera.rtsp_url}>
                          {row.camera.rtsp_url}
                        </td>
                        <td className="py-2 px-3 text-surface-400">{row.camera.username || '-'}</td>
                        <td className="py-2 px-3 uppercase text-[10px] text-surface-400 font-sans">
                          {row.camera.transport_protocol}
                        </td>
                        <td className="py-2 px-3 text-surface-300 font-sans">{row.camera.group_name || 'Default'}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </div>
          )}

          {/* Import Result Feedback */}
          {importResult && (
            <div className="p-4 rounded-xl border border-surface-700 bg-surface-850 space-y-3">
              <div className="flex items-center gap-2 text-emerald-400 font-medium text-sm">
                <CheckCircle2 size={18} />
                <span>Import Finished</span>
              </div>
              <div className="grid grid-cols-4 gap-3 text-center">
                <div className="p-2.5 rounded-lg bg-surface-900 border border-surface-800">
                  <div className="text-base font-semibold text-surface-100">{importResult.total}</div>
                  <div className="text-[11px] text-surface-400">Total</div>
                </div>
                <div className="p-2.5 rounded-lg bg-surface-900 border border-surface-800">
                  <div className="text-base font-semibold text-emerald-400">{importResult.imported}</div>
                  <div className="text-[11px] text-surface-400">Added</div>
                </div>
                <div className="p-2.5 rounded-lg bg-surface-900 border border-surface-800">
                  <div className="text-base font-semibold text-blue-400">{importResult.updated}</div>
                  <div className="text-[11px] text-surface-400">Updated</div>
                </div>
                <div className="p-2.5 rounded-lg bg-surface-900 border border-surface-800">
                  <div className="text-base font-semibold text-amber-400">{importResult.skipped}</div>
                  <div className="text-[11px] text-surface-400">Skipped</div>
                </div>
              </div>

              {importResult.errors.length > 0 && (
                <div className="mt-3 p-3 rounded-lg bg-rose-950/20 border border-rose-900/40 text-xs text-rose-300 space-y-1">
                  <div className="font-semibold flex items-center gap-1.5">
                    <AlertTriangle size={14} /> Warnings / Errors ({importResult.errors.length}):
                  </div>
                  <ul className="list-disc list-inside space-y-0.5 max-h-32 overflow-y-auto">
                    {importResult.errors.map((err, i) => (
                      <li key={i}>
                        Row {err.row} ({err.name}): {err.error}
                      </li>
                    ))}
                  </ul>
                </div>
              )}
            </div>
          )}
        </div>

        {/* Footer */}
        <div className="flex items-center justify-end gap-3 px-6 py-4 border-t border-surface-800 bg-surface-850">
          <button
            type="button"
            onClick={onClose}
            className="px-4 py-2 text-xs font-medium text-surface-300 hover:text-surface-100 hover:bg-surface-800 rounded-lg transition-colors"
          >
            {importResult ? 'Close' : 'Cancel'}
          </button>
          {!importResult && (
            <button
              type="button"
              disabled={selectedCount === 0 || isSubmitting}
              onClick={handleSubmit}
              className="flex items-center gap-2 px-4 py-2 text-xs font-medium text-white bg-primary-600 hover:bg-primary-500 disabled:opacity-50 disabled:cursor-not-allowed rounded-lg shadow-sm transition-colors"
            >
              {isSubmitting && <RefreshCw size={14} className="animate-spin" />}
              <span>{isSubmitting ? 'Importing...' : `Import ${selectedCount} Cameras`}</span>
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
