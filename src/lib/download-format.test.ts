import { describe, expect, it } from 'vitest';
import {
  batchSummary,
  extractUnavailableEntries,
  formatBytes,
  formatEta,
  formatSpeed,
  isRawSegmentStatusText,
} from './download-format';

describe('download-format utilities', () => {
  describe('formatBytes', () => {
    it('formats bytes under 1KB correctly', () => {
      expect(formatBytes(0)).toBe('0 B');
      expect(formatBytes(512)).toBe('512 B');
    });

    it('formats kilobytes correctly', () => {
      expect(formatBytes(1024)).toBe('1.0 KB');
      expect(formatBytes(1536)).toBe('1.5 KB');
    });

    it('formats megabytes correctly', () => {
      expect(formatBytes(1024 * 1024)).toBe('1.0 MB');
      expect(formatBytes(234 * 1024 * 1024)).toBe('234.0 MB');
      expect(formatBytes(512 * 1024 * 1024)).toBe('512.0 MB');
    });

    it('formats gigabytes correctly', () => {
      expect(formatBytes(1024 * 1024 * 1024)).toBe('1.00 GB');
      expect(formatBytes(2.5 * 1024 * 1024 * 1024)).toBe('2.50 GB');
    });
  });

  describe('formatSpeed', () => {
    it('formats 0 or negative speed as 0 KB/s', () => {
      expect(formatSpeed(0)).toBe('0 KB/s');
      expect(formatSpeed(-100)).toBe('0 KB/s');
    });

    it('formats KB/s speed', () => {
      expect(formatSpeed(512 * 1024)).toBe('512 KB/s');
    });

    it('formats MB/s speed', () => {
      expect(formatSpeed(2.5 * 1024 * 1024)).toBe('2.5 MB/s');
    });
  });

  describe('batch helpers (ITEM 8)', () => {
    it('detects raw dashsegments status text', () => {
      expect(isRawSegmentStatusText('[dashsegments] downloading segment 3')).toBe(true);
      expect(isRawSegmentStatusText('Downloading video')).toBe(false);
      expect(isRawSegmentStatusText(null)).toBe(false);
    });

    it('summarises a batch outcome from file_count vs batch_count', () => {
      expect(batchSummary({ fileCount: 34, batchCount: 37 })).toEqual({
        downloaded: 34,
        total: 37,
        missing: 3,
        unavailable: [],
      });
      expect(batchSummary({ fileCount: 1, batchCount: 1 })).toBeNull();
      expect(batchSummary({ fileCount: 5 })).toBeNull();
    });

    it('names unavailable entries only when the log identifies them', () => {
      const lines = [
        '[download] Downloading item 12 of 37',
        'ERROR: [youtube] abc123: Video unavailable',
        '[download] Downloading item 13 of 37',
      ];
      expect(extractUnavailableEntries(lines)).toEqual(['ERROR: [youtube] abc123: Video unavailable']);
      const summary = batchSummary({ fileCount: 36, batchCount: 37 }, lines);
      expect(summary?.unavailable).toEqual(['ERROR: [youtube] abc123: Video unavailable']);
    });
  });

  describe('formatEta', () => {
    it('returns empty string for non-positive or non-finite values', () => {
      expect(formatEta(null)).toBe('');
      expect(formatEta(undefined)).toBe('');
      expect(formatEta(0)).toBe('');
      expect(formatEta(-10)).toBe('');
      expect(formatEta(NaN)).toBe('');
      expect(formatEta(Infinity)).toBe('');
    });

    it('formats seconds (< 60s)', () => {
      expect(formatEta(45)).toBe('45s');
    });

    it('formats minutes and seconds (< 1h)', () => {
      expect(formatEta(200)).toBe('3m 20s');
      expect(formatEta(180)).toBe('3m');
    });

    it('formats hours and minutes (>= 1h)', () => {
      expect(formatEta(3600)).toBe('1h');
      expect(formatEta(3660)).toBe('1h 1m');
    });
  });
});
