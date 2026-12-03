import subprocess
import socket
import time
import json
import re

CAMERAS = [
    "rtsp://user1:Admin123@172.16.15.123:554/1/1",
    "rtsp://user1:Admin123@172.16.15.120:554/1/1",
    "rtsp://user1:Admin123@172.16.15.121:554/1/1",
    "rtsp://user1:Admin123@172.16.15.113:554/1/1",
    "rtsp://user1:Admin123@172.16.15.131:554/1/1",
    "rtsp://user1:Admin123@172.16.15.129:554/1/1",
    "rtsp://user1:Admin123@172.16.15.133:554/1/1",
    "rtsp://user1:Admin123@172.16.15.162:554/1/1",
    "rtsp://user1:Admin123@172.16.15.249:554/1/1",
    "rtsp://user1:Admin123@172.16.15.111:554/1/1",
    "rtsp://user1:Admin123@172.16.15.182:554/1/1",
]

def extract_ip_port(url):
    m = re.search(r'@([0-9\.]+):([0-9]+)', url)
    if m:
        return m.group(1), int(m.group(2))
    m = re.search(r'rtsp://([0-9\.]+)', url)
    if m:
        return m.group(1), 554
    return None, 554

def test_tcp(ip, port, timeout=2.0):
    t0 = time.time()
    try:
        s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        s.settimeout(timeout)
        s.connect((ip, port))
        latency_ms = (time.time() - t0) * 1000.0
        s.close()
        return True, latency_ms, None
    except Exception as e:
        return False, None, str(e)

def test_rtsp_probe(url, timeout=5):
    # ffprobe json command
    cmd = [
        "ffprobe",
        "-v", "error",
        "-rtsp_transport", "tcp",
        "-show_entries", "stream=index,codec_name,codec_type,width,height,r_frame_rate,bit_rate",
        "-show_entries", "format=format_name,duration,bit_rate",
        "-of", "json",
        "-analyzeduration", "2000000",
        "-probesize", "2000000",
        "-timeout", "3000000",
        url
    ]
    try:
        proc = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
        if proc.returncode == 0:
            data = json.loads(proc.stdout.decode('utf-8', errors='ignore'))
            video_stream = None
            for s in data.get('streams', []):
                if s.get('codec_type') == 'video':
                    video_stream = s
                    break
            return True, video_stream, None
        else:
            err = proc.stderr.decode('utf-8', errors='ignore').strip()
            return False, None, err[:150]
    except subprocess.TimeoutExpired:
        return False, None, f"Timeout after {timeout}s"
    except Exception as e:
        return False, None, str(e)

def main():
    print("=" * 80)
    print("🔍 RTSP CAMERA FLEET CONNECTIVITY & STREAM PROBE TEST")
    print("=" * 80)
    
    results = []
    
    # Remove duplicates while preserving order
    unique_urls = list(dict.fromkeys(CAMERAS))
    
    for idx, url in enumerate(unique_urls, 1):
        ip, port = extract_ip_port(url)
        print(f"\n[{idx}/{len(unique_urls)}] Testing Camera at {ip}:{port}...")
        
        # 1. TCP connectivity
        tcp_ok, latency, tcp_err = test_tcp(ip, port)
        if not tcp_ok:
            print(f"  ❌ TCP Connection Failed: {tcp_err}")
            results.append({
                "ip": ip,
                "port": port,
                "tcp": False,
                "latency_ms": None,
                "rtsp": False,
                "codec": None,
                "resolution": None,
                "fps": None,
                "error": f"TCP {tcp_err}"
            })
            continue
            
        print(f"  ✓ TCP Port 554 Open (Latency: {latency:.1f}ms)")
        
        # 2. RTSP probe
        rtsp_ok, stream_info, rtsp_err = test_rtsp_probe(url)
        if rtsp_ok and stream_info:
            codec = stream_info.get('codec_name', 'unknown').upper()
            w = stream_info.get('width', 0)
            h = stream_info.get('height', 0)
            res = f"{w}x{h}" if w and h else "Unknown"
            
            # Parse fps
            fps_str = stream_info.get('r_frame_rate', '')
            fps = 0.0
            if '/' in fps_str:
                num, den = fps_str.split('/')
                if float(den) > 0:
                    fps = round(float(num) / float(den), 2)
            elif fps_str:
                try:
                    fps = round(float(fps_str), 2)
                except:
                    pass
                    
            print(f"  ✓ RTSP Stream Valid: Codec={codec}, Resolution={res}, FPS={fps}")
            results.append({
                "ip": ip,
                "port": port,
                "tcp": True,
                "latency_ms": round(latency, 1),
                "rtsp": True,
                "codec": codec,
                "resolution": res,
                "fps": fps,
                "error": None
            })
        else:
            print(f"  ⚠️ RTSP Handshake / Stream Error: {rtsp_err}")
            results.append({
                "ip": ip,
                "port": port,
                "tcp": True,
                "latency_ms": round(latency, 1),
                "rtsp": False,
                "codec": None,
                "resolution": None,
                "fps": None,
                "error": rtsp_err or "RTSP probe failed"
            })

    print("\n" + "=" * 80)
    print("📊 SUMMARY OF CAMERA PROBE RESULTS")
    print("=" * 80)
    print(f"{'Camera IP':<18} | {'TCP Ping':<10} | {'RTSP Stream':<12} | {'Codec':<8} | {'Resolution':<12} | {'FPS':<6} | {'Status/Error'}")
    print("-" * 80)
    for r in results:
        tcp_status = f"{r['latency_ms']}ms" if r['tcp'] else "OFFLINE"
        rtsp_status = "STREAMING" if r['rtsp'] else "ERROR"
        codec = r['codec'] or "-"
        res = r['resolution'] or "-"
        fps = str(r['fps']) if r['fps'] else "-"
        err = r['error'] or "OK (Active)"
        print(f"{r['ip']:<18} | {tcp_status:<10} | {rtsp_status:<12} | {codec:<8} | {res:<12} | {fps:<6} | {err}")

    print("=" * 80)

if __name__ == '__main__':
    main()
