"""Checks for the desktop performance runner, without a desktop or a Mac."""

import plistlib
import subprocess
import unittest
from unittest.mock import patch

import performance as perf


class ProcessCounters(unittest.TestCase):
    def test_rates_use_only_the_measured_window_but_peak_includes_startup(self):
        mib = 1024 * 1024
        rows = [
            (1, dict(peak=120*mib, footprint=120*mib, interrupts=0, instructions=0, energy_nj=0)),
            (5, dict(peak=120*mib, footprint=100*mib, interrupts=9, instructions=250, energy_nj=900_000_000)),
            (7.5, dict(peak=120*mib, footprint=90*mib, interrupts=14, instructions=450, energy_nj=925_000_000)),
        ]
        self.assertEqual(perf.mac_metrics(rows), dict(
            peak_footprint_mib=120, footprint_mib=95, interrupt_wakeups_s=2,
            instructions_s=80, cpu_energy_j=0.025, cpu_mw=10, energy_window_s=2.5))
        self.assertEqual(perf.mac_metrics(rows[:2]), {'peak_footprint_mib': 120})

    def test_missing_stopped_or_reset_counters_are_not_savings(self):
        row = dict(peak=0, footprint=0, interrupts=0, instructions=1, energy_nj=500)
        self.assertEqual(perf.mac_metrics([]), {})
        self.assertEqual(perf.mac_metrics([(5, row), (10, row)]), {})
        self.assertEqual(perf.mac_metrics([(5, row), (10, dict(row, energy_nj=1, instructions=0))]), {})
        self.assertEqual(perf.mac_metrics([(5, row), (5, dict(row, energy_nj=600))]), {})

    def test_mac_reader_uses_the_v6_layout_and_copies_each_snapshot(self):
        def read(pid, flavor, words):
            self.assertEqual((flavor, len(words)), (6, 58))
            for i in range(len(words)):
                words[i] = pid + i
            return 0

        with patch('ctypes.CDLL') as lib:
            lib.return_value.proc_pid_rusage.side_effect = read
            counters = perf.mac_reader()
            first = counters(100)
            self.assertEqual(counters(200)['energy_nj'], 242)
            self.assertEqual(first, dict(footprint=109, peak=130, interrupts=105,
                                         instructions=131, energy_nj=142))

    def test_no_libproc_or_failed_read(self):
        with patch('ctypes.CDLL', side_effect=OSError):
            self.assertIsNone(perf.mac_reader())
        with patch('ctypes.CDLL') as lib:
            lib.return_value.proc_pid_rusage.return_value = -1
            self.assertIsNone(perf.mac_reader()(123))

    def test_battery_only_includes_numeric_readings(self):
        readings = dict(CurrentCapacity=73, ExternalConnected=False, Amperage=-650, UpdateTime=99)
        data = plistlib.dumps([dict(readings, SerialNumber='private', Voltage={'id': 'private'})])
        with patch('subprocess.check_output', return_value=data):
            self.assertEqual(perf.battery(), readings)

    def test_missing_or_unreadable_battery(self):
        for data in [b'', b'<?xml version="1.0"?><plist>', plistlib.dumps([]), plistlib.dumps([42])]:
            with patch('subprocess.check_output', return_value=data):
                self.assertIsNone(perf.battery())
        with patch('subprocess.check_output', side_effect=subprocess.TimeoutExpired('ioreg', 3)):
            self.assertIsNone(perf.battery())


class Playback(unittest.TestCase):
    def result(self, log=''):
        text = ('perf: first_sample_us=231900\n'
                'perf: second=2 pos_ms=1700 playing=true tray=true\n'
                'perf: second=12 pos_ms=11786 playing=true tray=true\n')
        return dict(perf.metrics(text + log), case='tray', duration_s=12, pass_exit=True,
                    samples=[[5, 120, .25]], index_bad=False)

    def test_glitch_or_device_error_fails_even_if_the_song_keeps_playing(self):
        self.assertTrue(perf.passed(self.result('audio: output device at 48000 Hz'), False))
        for log in ['audio: output device glitch, playing on: late', 'audio: output device error: lost']:
            r = self.result(log)
            self.assertEqual(r['audio_warnings'], 1)
            self.assertFalse(perf.passed(r, False))

    def test_restoring_or_pausing_during_measurement_fails_even_if_playback_resumes(self):
        for case in ('tray', 'minimized'):
            r = self.result()
            r['case'] = case
            for probe in r['probes']:
                probe[case] = 'true'
            middle = dict(r['probes'][0], second='7', pos_ms='6700')
            r['probes'].insert(1, middle)
            self.assertTrue(perf.passed(r, False))
            for field in (case, 'playing'):
                middle[field] = 'false'
                self.assertFalse(perf.passed(r, False))
                middle[field] = 'true'

    def test_hidden_playback_must_keep_advancing(self):
        r = self.result()
        r['duration_s'] = 90
        self.assertFalse(perf.passed(r, False))
        r['probes'][-1].update(second='90', pos_ms='89830')
        self.assertTrue(perf.passed(r, False))
        r['probes'][0]['tray'] = 'false'
        self.assertFalse(perf.passed(r, False))
