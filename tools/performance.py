#!/usr/bin/env python3
"""Run Groova in disposable, muted desktop profiles. See docs/performance.md."""

import argparse
import concurrent.futures
import contextlib
import http.server
import json
import math
import os
from pathlib import Path
import platform
import re
import statistics
import subprocess
import tempfile
import threading
import time


CASES = ('startup', 'thumbs', 'index', 'idle', 'idle-draw', 'selection', 'short', 'large', 'seek',
         'gapless', 'crossfade', 'switch', 'minimized', 'tray', '720p', '1080p',
         'soak', 'account', 'room')
DEFAULT = ('startup', 'index', 'selection', 'short', 'large', 'seek', 'idle')


def ffmpeg(path, *args):
    if not path.exists():
        subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', *args, str(path)], check=True)
    return path


def audio(root, long=False):
    short = ffmpeg(root / 'short.mp3', '-f', 'lavfi', '-i', 'sine=frequency=110:duration=30',
                   '-c:a', 'libmp3lame', '-b:a', '320k')
    if not long:
        return short
    return ffmpeg(root / 'large.mp3', '-stream_loop', '59', '-i', str(short), '-c:a', 'copy')


def library(profile, count, source=None, seconds=30):
    # Distinct IDs sharing a real file test prefetch without duplicating media on disk.
    songs = {}
    for i in range(count):
        key = f'x{i:010d}'
        track = dict(id=key, title='Synthetic track ' + key, duration=seconds, thumbs=[],
                     album=dict(name='Example collection'), artists=[dict(name='Sample artist')])
        songs[key] = dict(path=str(source or profile / (key + '.mp3')),
                          duration_ms=seconds * 1000, track=track)
    (profile / 'downloads.json').write_text(json.dumps(songs), encoding='utf-8')
    return 'id:' + ','.join(songs)


@contextlib.contextmanager
def video(root, height):
    """Local, seekable fragmented H.264. Do not fetch a media URL or need a login."""
    path = ffmpeg(root / f'{height}.mp4', '-f', 'lavfi', '-i',
                  f'testsrc2=size={height*16//9}x{height}:rate=30:duration=14',
                  '-c:v', 'libx264', '-preset', 'veryfast', '-g', '30', '-threads', '3',
                  '-movflags', '+frag_keyframe+empty_moov+default_base_moof+global_sidx')
    data = path.read_bytes()
    start = 0
    while data[start+4:start+8] != b'sidx':
        size = int.from_bytes(data[start:start+4], 'big')
        if size < 8:
            raise ValueError('missing sidx in video fixture')
        start += size
    end = start + int.from_bytes(data[start:start+4], 'big') - 1

    class Serve(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            match = re.fullmatch(r'/\?fixture=1&range=(\d+)-(\d+)', self.path)
            if not match:
                return self.send_error(404)
            a, b = map(int, match.groups())
            if not 0 <= a <= b < len(data):
                return self.send_error(416)
            self.send_response(200)
            self.send_header('Content-Length', str(b - a + 1))
            self.end_headers()
            self.wfile.write(memoryview(data)[a:b+1])

    with http.server.ThreadingHTTPServer(('127.0.0.1', 0), Serve) as server:
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            yield f'{server.server_port}:{start}:{end}'
        finally:
            server.shutdown()
            thread.join()


def usage(pid):
    if os.name == 'nt':
        import psutil
        try:
            p = psutil.Process(pid)
            cpu = p.cpu_times()
            return p.memory_info().rss / 1048576, cpu.user + cpu.system
        except psutil.NoSuchProcess:
            return None
    line = subprocess.run(['ps', '-p', str(pid), '-o', 'rss=,time='], capture_output=True, text=True).stdout.split()
    if len(line) != 2:
        return None
    seconds = 0
    for part in line[1].split(':'):
        seconds = seconds * 60 + float(part)
    return int(line[0]) / 1024, seconds


def mac_reader():
    """Extra per-process counters, independent of the usual ps samples."""
    try:
        import ctypes as c
        read = c.CDLL('/usr/lib/libproc.dylib').proc_pid_rusage
    except (ImportError, AttributeError, OSError):
        return None
    read.argtypes = (c.c_int, c.c_int, c.c_void_p)
    read.restype = c.c_int
    # Darwin sys/resource.h, rusage_info_v6: 16-byte UUID followed by 56 uint64s,
    # including the nine reserved words. Keep all of them for the kernel's write.
    words = (c.c_uint64 * 58)()

    def counters(pid):
        if read(pid, 6, words) != 0:
            return None
        return dict(footprint=words[9], peak=words[30], interrupts=words[5],
                    instructions=words[31], energy_nj=words[42])
    return counters


def battery():
    """System-wide snapshots, not energy attributable to Groova. Never save device IDs."""
    import plistlib
    from xml.parsers.expat import ExpatError
    try:
        data = subprocess.check_output(['ioreg', '-rc', 'AppleSmartBattery', '-a'], timeout=3)
        devices = plistlib.loads(data)
    except (OSError, subprocess.SubprocessError, ValueError, ExpatError, plistlib.InvalidFileException):
        return None
    if not isinstance(devices, list) or not devices or not isinstance(devices[0], dict):
        return None
    info = devices[0]
    keys = ('ExternalConnected', 'CurrentCapacity', 'MaxCapacity', 'Voltage', 'Amperage', 'UpdateTime')
    return {key: info[key] for key in keys if isinstance(info.get(key), int)} or None


def mac_metrics(rows):
    result = {}
    if not rows:
        return result
    peak = max(row['peak'] for _, row in rows)
    if peak:
        result['peak_footprint_mib'] = round(peak / 1048576, 2)
    steady = [(t, row) for t, row in rows if t >= 5]
    if len(steady) < 2:
        return result
    footprints = [row['footprint'] for _, row in steady if row['footprint']]
    if footprints:
        result['footprint_mib'] = round(statistics.median(footprints) / 1048576, 2)
    (start, a), (end, b) = steady[0], steady[-1]
    elapsed = end - start
    # Unsupported counters can read zero or stop advancing. Don't report a power saving.
    if elapsed > 0:
        for field, name in [('interrupts', 'interrupt_wakeups_s'), ('instructions', 'instructions_s')]:
            if b[field] > a[field]:
                result[name] = round((b[field] - a[field]) / elapsed, 2)
        energy = b['energy_nj'] - a['energy_nj']
        if energy > 0:
            result.update(cpu_energy_j=round(energy / 1e9, 6), cpu_mw=round(energy / elapsed / 1e6, 3),
                          energy_window_s=round(elapsed, 3))
    return result


def metrics(text):
    def numbers(pattern, convert=int):
        return list(map(convert, re.findall(pattern, text)))

    times = {key: int(n) / 1000 for key, n in re.findall(r'perf: (\w+)_us=(\d+)', text)}
    frames = sorted(numbers(r' frame=\d+ ui_us=(\d+)'))
    probes = [dict(re.findall(r'(\w+)=(\w+)', line)) for line in text.splitlines() if 'perf: second=' in line]
    result = dict(stages_ms=times, ui_passes=len(frames), probes=probes,
                  errors=len(re.findall(r'\bERROR\b|panicked at', text)),
                  audio_warnings=text.count('audio: output device glitch') + text.count('audio: output device error'),
                  starts=text.count('audio: start generation'), gapless=text.count('audio: gapless switched'),
                  crossfades=text.count('crossfade into generation'), prefetches=text.count('prefetch x'),
                  selected=max(numbers(r'perf: selected=(\d+)'), default=0),
                  buffers=max(numbers(r'(\d+) audio buffers'), default=0),
                  audio_mib=max(numbers(r'audio buffers \(([\d.]+) MB', float), default=None),
                  queued_mib=max(numbers(r'video_bytes=(\d+)'), default=0) / 1048576,
                  presented=text.count('perf: video_pts='))
    if frames:
        result['ui_p95_ms'] = frames[math.ceil(.95 * len(frames)) - 1] / 1000
    decoder = re.search(r'decoder ready at .*? in ([\d.]+)(ns|µs|ms|s)', text)
    if decoder:
        result['decoder_ms'] = float(decoder[1]) * {'ns': 1e-6, 'µs': .001, 'ms': 1, 's': 1000}[decoder[2]]
    return result


def run(args, root, profile, name, duration, **extra):
    log = root / (name + '.log')
    log.write_text('')
    home = profile / 'home.json'
    stamp = home.stat().st_mtime_ns if home.exists() else None
    env = {k: v for k, v in os.environ.items() if not k.startswith('YTM_')}
    env.update(YTM_DATA_DIR=str(profile), YTM_LOG=str(log), YTM_MUTE='1', YTM_BACKGROUND='1',
               YTM_MEM='1', RUST_LOG='warn,groova=info,groova::audio=debug,groova::backend=debug', **extra)
    if not args.legacy:
        env.update(YTM_PERF='1', YTM_PERF_QUIT=str(duration))
        if name not in ('idle', 'idle-draw'):
            env['YTM_PERF_PROBE'] = '1'
    read_mac = mac_reader() if args.mac_energy else None
    before = battery() if args.mac_energy else None
    mac = []
    start = time.monotonic()
    p = subprocess.Popen([args.binary], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    samples = []
    ui = updated = None
    next_sample = .1
    stopped = False
    try:
        while p.poll() is None:
            age = time.monotonic() - start
            if age > duration + (0 if args.legacy else 12):
                stopped = True
                break
            if ui is None and age < 10 and 'mem:' in log.read_text(errors='replace'):
                ui = round(age * 1000)
            if updated is None and home.exists() and home.stat().st_mtime_ns != stamp:
                updated = round(age * 1000)
            if age >= next_sample:
                if read_mac and age < duration:
                    counters = read_mac(p.pid)
                    if counters:
                        mac.append((age, counters))
                sample = usage(p.pid)
                if sample and sample[0] > 0:  # ps can see the exiting process with zero RSS.
                    samples.append([round(age, 3), round(sample[0], 2), round(sample[1], 3)])
                next_sample += .1 if age < 3 else .25 if age < 60 else 5
            time.sleep(.005 if ui is None and age < 10 else .015 if updated is None and age < 10 else .04 if age < 60 else .5)
    finally:
        if p.poll() is None:
            p.terminate()
            try:
                p.wait(timeout=5)
            except subprocess.TimeoutExpired:
                p.kill()
                p.wait()
    result = metrics(log.read_text(errors='replace'))
    result.update(case=name, duration_s=duration, cached=stamp is not None, ui_wall_ms=ui, home_write_ms=updated,
                  elapsed_s=round(time.monotonic() - start, 3), samples=samples,
                  peak_mib=max((s[1] for s in samples), default=None), exit=p.returncode,
                  pass_exit=(args.legacy and stopped) or (not stopped and p.returncode == 0),
                  index_bad=((profile / 'downloads.json.bad').exists() if args.legacy
                             else 'downloads_ready' not in result['stages_ms']))
    # Ignore initialization, but include all of the steady-state interval.
    tail = [s for s in samples if s[0] >= 5 and s[0] < duration]
    if len(tail) > 1:
        a, b = tail[0], tail[-1]
        result['cpu_pct'] = round(100 * (b[2] - a[2]) / (b[0] - a[0]), 2)
        result['steady_mib'] = round(statistics.median(s[1] for s in tail), 2)
    if args.mac_energy:
        result.update(mac_metrics(mac))
        after = battery()
        if before and after:
            result.update(system_battery_start=before, system_battery_end=after)
    return result


def passed(r, legacy):
    case = r['case']
    if not r['pass_exit'] or not r['samples'] or r['index_bad'] or r['errors'] or r['audio_warnings']:
        return False
    if legacy:
        return r['ui_wall_ms'] is not None and (case not in ('short', 'large') or r['starts'] > 0)
    probes = r['probes']
    stages = r['stages_ms']
    if case in ('cold', 'warm', 'idle', 'idle-draw', 'thumbs', 'index'):
        return ('home_ready' in stages and 'first_ui' in stages and 'downloads_ready' in stages
                and (case != 'warm' or r['cached']))
    if case == 'selection':
        return r['selected'] == 10000 and r['ui_passes'] >= 10 and 'deferred_home' in stages
    if case == 'account':
        return any(p['signed_in'] == p['library'] == 'true' for p in probes)
    playing = [int(p['pos_ms']) for p in probes if p['playing'] == 'true']
    if not playing or max(playing) < 500 or 'first_sample' not in stages:
        return False
    if case == 'seek':
        return max(playing) > 800000 and 2000 <= playing[-1] < 20000
    if case == 'switch':
        return r['starts'] >= 101
    if case == 'soak':
        return r['elapsed_s'] >= 7200 and len(playing) >= 6800 and r['gapless'] + r['starts'] >= 4
    if case in ('720p', '1080p'):
        return (any(p['video_height'] == case[:-1] for p in probes) and r['presented'] >= 200
                and 0 < r['queued_mib'] <= 48)
    if case in ('host', 'guest'):
        # The host plays for a few seconds, then seeks to 15 s. Both instances
        # must follow the jump while connected, not just play independently.
        positions = [int(p['pos_ms']) for p in probes if p[case] == p['playing'] == 'true']
        return any(a < 8000 and b >= 14500 for a, b in zip(positions, positions[1:]))
    if case in ('tray', 'minimized'):
        # Don't count a pause, a restored window or a player stuck just after hiding
        # as a saving. Allow the same startup interval as the process counters.
        if any(p[case] != 'true' or p['playing'] != 'true' for p in probes if int(p['second']) >= 5):
            return False
        hidden = [int(p['pos_ms']) for p in probes if p[case] == p['playing'] == 'true']
        return (len(hidden) >= 2 and hidden[-1] >= (r['duration_s'] - 3) * 1000
                and hidden[-1] - hidden[0] >= (r['duration_s'] - 5) * 1000)
    if case == 'gapless':
        return r['gapless'] > 0
    if case == 'crossfade':
        return r['crossfades'] > 0
    return r['prefetches'] > 0 and 0 < (r['audio_mib'] or 0) <= 20


def scenario(args, root, case):
    with tempfile.TemporaryDirectory(dir=root) as folder, contextlib.ExitStack() as stack:
        profile = Path(folder)
        if case == 'account':
            yield run(args, root, args.test_account, case, 20, YTM_PAGE='library', YTM_PERF_DRAW='1')
            return
        settings = {'discord_enabled': '0', 'autoplay': '0'}
        extra = {}
        duration = 5
        if case == 'thumbs':
            (profile / 'thumbs').mkdir()
            for i in range(10000):
                (profile / 'thumbs' / f'{i:016x}').write_bytes(b'x' * 1024)
        elif case == 'index':
            library(profile, 10000)
        elif case == 'selection':
            settings['start_page'] = 'downloads'
            library(profile, 10000, audio(root))
            extra.update(YTM_PERF_DRAW='1', YTM_PERF_SELECT='1')
        elif case in ('idle', 'idle-draw'):
            duration = 20
            if case == 'idle-draw':
                # Exercise a drawn Home at the normal first-launch window size.
                extra.update(YTM_PERF_DRAW='1', YTM_SIZE='1200x780')
        elif case == 'room':
            guest = profile / 'guest'
            guest.mkdir()
            local = dict(YTM_JAM_SERVER=f'ws://127.0.0.1:{args.port}', YTM_JAM_STUN='')
            for p in (profile, guest):
                library(p, 2, audio(root))
                (p / 'app.ron').write_text(json.dumps(settings))
            # A relay can reserve the old room for a reconnect. Use a new code per run.
            number = time.monotonic_ns()
            code = ''.join(str(2 + ((number >> shift) & 7)) for shift in range(0, 18, 3))
            with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
                host = pool.submit(run, args, root, profile, 'host', 20, **local,
                                   YTM_JAM_HOST=code, YTM_JAM_SCRIPT='7:list=x0000000000+x0000000001,13:seek=15')
                time.sleep(4)
                joined = run(args, root, guest, 'guest', 14, **local, YTM_JAM_JOIN=code)
                yield host.result()
                yield joined
            return
        elif case != 'startup':
            hidden = case in ('minimized', 'tray')
            large = case in ('large', 'seek', 'soak', 'switch') or (hidden and args.hidden_seconds >= 30)
            count = 101 if case == 'switch' else 5 if case == 'soak' else 2
            extra['YTM_SMOKE'] = library(profile, count, audio(root, large), 1800 if large else 30)
            if case in ('720p', '1080p'):
                settings['video_quality'] = case[:-1]
                spec = stack.enter_context(video(root, int(case[:-1])))
                extra.update(YTM_PERF_VIDEO=spec, YTM_VIDEO='1', YTM_NOWPLAYING='1', YTM_PERF_DRAW='1')
                duration = 11
            elif case == 'soak':
                duration = 7205
            elif case == 'switch':
                extra['YTM_SKIP'] = '0.55'
                duration = 125
            elif case == 'seek':
                extra.update(YTM_SEEK='900', YTM_SEEK_LATER='3@4')
                duration = 9
            elif case in ('gapless', 'crossfade'):
                settings.update(gapless='1', crossfade=str(int(case == 'crossfade')), crossfade_secs='2')
                extra['YTM_SEEK'] = '22'
                duration = 13
            elif hidden:
                extra['YTM_PERF_WINDOW'] = case
                duration = args.hidden_seconds
        (profile / 'app.ron').write_text(json.dumps(settings))
        for name in (('cold', 'warm') if case == 'startup' else (case,)):
            yield run(args, root, profile, name, duration, **extra)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path)
    parser.add_argument('--cases', choices=CASES, nargs='+', default=DEFAULT)
    parser.add_argument('--repeat', type=int, default=1)
    parser.add_argument('--legacy', action='store_true', help='pre-instrumentation binary; terminate after sampling')
    parser.add_argument('--mac-energy', action='store_true', help='macOS process counters and whole-system battery snapshots')
    parser.add_argument('--hidden-seconds', type=int, default=12, help='duration of minimized and tray runs (12–1790 s)')
    parser.add_argument('--port', type=int, default=8787, help='local jam relay port')
    parser.add_argument('--test-account', type=Path, help='dedicated, already signed-in test profile only')
    parser.add_argument('--output', type=Path, required=True, help='append measurements in JSON Lines format')
    args = parser.parse_args()
    args.binary = args.binary.resolve(strict=True)
    if args.mac_energy and platform.system() != 'Darwin':
        parser.error('--mac-energy requires macOS')
    if not 12 <= args.hidden_seconds <= 1790:
        parser.error('--hidden-seconds must be between 12 and 1790 to stay within one track')
    if args.repeat < 1 or not 1 <= args.port <= 65535:
        parser.error('invalid repeat count or port')
    if 'account' in args.cases:
        if not args.test_account or not (args.test_account / '.groova-benchmark').is_file():
            parser.error('account needs --test-account with a .groova-benchmark marker')
        args.test_account = args.test_account.resolve(strict=True)
    if args.legacy and set(args.cases) - {'startup', 'thumbs', 'index', 'short', 'large', 'idle'}:
        parser.error('legacy supports startup, thumbs, index, short, large and idle only')
    success = True
    with tempfile.TemporaryDirectory(prefix='groova-bench-') as tmp, args.output.open('a', encoding='utf-8') as out:
        for _ in range(args.repeat):
            for case in args.cases:
                for result in scenario(args, Path(tmp), case):
                    result.update(ok=passed(result, args.legacy), platform=platform.platform(),
                                  binary_bytes=args.binary.stat().st_size, legacy=args.legacy)
                    print(json.dumps(result), file=out, flush=True)
                    print({k: v for k, v in result.items() if k not in ('samples', 'probes', 'platform')}, flush=True)
                    success &= result['ok']
    return 0 if success else 1


if __name__ == '__main__':
    raise SystemExit(main())
