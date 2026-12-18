import { describe, expect, it, vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
    if (cmd === 'nami_get_history') {
      return [
        {
          id: 'tiktok_123',
          platform: 'tiktok',
          post_id: '123',
          author: 'creator',
          url: 'https://tiktok.com/@creator/video/123',
          file_path: '/path/to/video.mp4',
          file_size: 1024,
          sha256: null,
          downloaded_at: 1731280000
        }
      ];
    }
    if (cmd === 'nami_reconcile_disk') {
      return { checked: 10, removed: 2 };
    }
    if (cmd === 'nami_delete_history_record') {
      return true;
    }
    if (cmd === 'nami_pull_creator') {
      return {
        success: true,
        profile_url: args?.profileUrl,
        platform: args?.platform,
        username: 'creator',
        files_downloaded: 2,
        message: 'Successfully downloaded 2 files',
        early_exited: true,
        stages: [
          {
            stage: 'photos',
            status: 'partial',
            files_downloaded: 2,
            skipped_count: 3,
            partial_reason: 'rate-limit',
            output_folder: '/downloads/Nami/Instagram/creator/photos',
            resume_recommended: true,
          },
        ],
        partial: true,
        resume_recommended: true,
      };
    }
    if (cmd === 'nami_pull_all_creators') {
      return {
        total: 1,
        succeeded: 1,
        failed: 0,
        total_downloaded: 2,
        partial_count: 1,
        results: [
          {
            success: true,
            profile_url: 'https://instagram.com/creator',
            platform: 'instagram',
            username: 'creator',
            files_downloaded: 2,
            message: 'OK',
            early_exited: true,
            stages: [],
            partial: true,
            resume_recommended: true,
          },
        ],
      };
    }
    if (cmd === 'nami_migrate_output_directory') {
      return {
        old_base: args?.oldDir,
        new_base: args?.newDir,
        dry_run: args?.dryRun,
        profiles_found: 2,
        archives_found: 1,
        archive_entries_counted: 42,
        files_moved: 0,
        conflicts: 0,
        notes: [],
      };
    }
    if (cmd === 'nami_check_profile') {
      return {
        username: 't1sfye',
        platform: args?.platform,
        profile_url: 'https://www.tiktok.com/@t1sfye',
        total_posts: 56,
        photo_posts: 10,
        photo_files: 25,
        video_posts: 46,
        video_files: 46,
        other_files: null,
        already_on_disk: 56,
        new_posts: 0,
        verified: true,
        source: 'enumeration',
        checked_at: 1765500000,
        message: '',
      };
    }
    if (cmd === 'nami_clear_profile_check') {
      return true;
    }
    if (cmd === 'nami_download_log_summary') {
      return {
        platform: args?.platform,
        username: args?.username,
        total: 198,
        lastCheckedAt: 1765500000,
        lastResult: '0 new',
      };
    }
    if (cmd === 'nami_download_log_entries') {
      return [
        {
          mediaId: '7293847561029384756',
          platform: args?.platform,
          profile: args?.username,
          mediaKind: 'video',
          format: 'mp4',
          quality: '1080p',
          downloadedAt: 1765500000,
          status: 'downloaded',
          source: 'pull',
        },
      ];
    }
    if (cmd === 'nami_download_log_clear') {
      return 198;
    }
    if (cmd === 'nami_download_log_export') {
      return '{"version":1,"entries":[]}';
    }
    if (cmd === 'nami_download_log_import') {
      return 42;
    }
    if (cmd === 'nami_detect_browsers') {
      return [
        {
          id: 'chrome',
          name: 'Google Chrome',
          engine: 'chrome',
          profile_dir: '/path/to/chrome',
          available: true,
          is_default: true,
        },
        {
          id: 'firefox',
          name: 'Mozilla Firefox',
          engine: 'firefox',
          profile_dir: '/path/to/firefox',
          available: false,
          is_default: false,
        },
      ];
    }
    if (cmd === 'nami_extract_browser_cookies') {
      return 'Successfully extracted 8 cookies from Mozilla Firefox';
    }
    if (cmd === 'nami_save_app_settings') {
      return 'Settings saved successfully';
    }
    return null;
  })
}));

import { invoke } from '@tauri-apps/api/core';
import {
  loadNamiHistory,
  reconcileNamiDisk,
  deleteNamiHistoryRecord,
  pullCreator,
  pullAllCreators,
  migrateOutputDirectory,
  detectBrowsers,
  extractBrowserCookies,
  saveAppSettings,
  checkProfile,
  clearProfileCheck,
  downloadLogSummary,
  downloadLogEntries,
  downloadLogClear,
  downloadLogExport,
  downloadLogImport,
} from './nami';

describe('nami api history and ledger', () => {
  it('calls nami_get_history and returns records', async () => {
    const history = await loadNamiHistory('tiktok', 10, 0);
    expect(history.length).toBe(1);
    expect(history[0].id).toBe('tiktok_123');
    expect(history[0].platform).toBe('tiktok');
  });

  it('calls nami_reconcile_disk and returns count', async () => {
    const res = await reconcileNamiDisk();
    expect(res.checked).toBe(10);
    expect(res.removed).toBe(2);
  });

  it('calls nami_delete_history_record and returns status', async () => {
    const ok = await deleteNamiHistoryRecord('tiktok_123');
    expect(ok).toBe(true);
  });

  it('calls nami_pull_creator and returns pull result', async () => {
    const res = await pullCreator('https://instagram.com/creator', 'instagram');
    expect(res.success).toBe(true);
    expect(res.files_downloaded).toBe(2);
    expect(res.early_exited).toBe(true);
    expect(res.partial).toBe(true);
    expect(res.resume_recommended).toBe(true);
    expect(res.stages?.[0].stage).toBe('photos');
    expect(res.stages?.[0].partial_reason).toBe('rate-limit');
    expect(res.stages?.[0].skipped_count).toBe(3);
  });

  it('sends no early-exit threshold by default (backend ignores it for profile pulls)', async () => {
    await pullCreator('https://instagram.com/creator', 'instagram');
    const call = vi.mocked(invoke).mock.calls.find((c) => c[0] === 'nami_pull_creator');
    expect((call?.[1] as Record<string, unknown>)?.earlyExitThreshold).toBeNull();
    expect((call?.[1] as Record<string, unknown>)?.fullCheck).toBe(false);
  });

  it('passes fullCheck=true through for a full check pull', async () => {
    await pullCreator('https://instagram.com/creator', 'instagram', 'all', undefined, 'dl_1', true);
    const calls = vi.mocked(invoke).mock.calls.filter((c) => c[0] === 'nami_pull_creator');
    const call = calls[calls.length - 1];
    expect(call?.[1]).toEqual({
      profileUrl: 'https://instagram.com/creator',
      platform: 'instagram',
      contentType: 'all',
      earlyExitThreshold: null,
      downloadId: 'dl_1',
      fullCheck: true,
    });
  });

  it('calls nami_pull_all_creators and returns batch summary', async () => {
    const summary = await pullAllCreators('instagram');
    expect(summary.total).toBe(1);
    expect(summary.succeeded).toBe(1);
    expect(summary.total_downloaded).toBe(2);
    expect(summary.partial_count).toBe(1);
  });

  it('calls nami_migrate_output_directory as a dry run by default', async () => {
    const report = await migrateOutputDirectory('/old', '/new');
    expect(report.dry_run).toBe(true);
    expect(report.profiles_found).toBe(2);
    expect(report.archive_entries_counted).toBe(42);
    const real = await migrateOutputDirectory('/old', '/new', false);
    expect(real.dry_run).toBe(false);
  });

  it('calls nami_detect_browsers and returns detected browsers', async () => {
    const browsers = await detectBrowsers();
    expect(browsers.length).toBe(2);
    expect(browsers[0].id).toBe('chrome');
    expect(browsers[0].is_default).toBe(true);
  });

  it('calls nami_extract_browser_cookies and returns result string', async () => {
    const res = await extractBrowserCookies('firefox', 'instagram');
    expect(res).toContain('extracted 8 cookies');
  });

  it('calls nami_check_profile with input + platform and returns counts', async () => {
    const res = await checkProfile('@t1sfye', 'tiktok');
    expect(res.total_posts).toBe(56);
    expect(res.photo_files).toBe(25);
    expect(res.new_posts).toBe(0);
    expect(res.source).toBe('enumeration');
    const call = vi.mocked(invoke).mock.calls.find((c) => c[0] === 'nami_check_profile');
    expect(call?.[1]).toEqual({ input: '@t1sfye', platform: 'tiktok', progressId: null });
  });

  it('calls nami_clear_profile_check with input + platform', async () => {
    const ok = await clearProfileCheck('@t1sfye', 'tiktok');
    expect(ok).toBe(true);
    const call = vi.mocked(invoke).mock.calls.find((c) => c[0] === 'nami_clear_profile_check');
    expect(call?.[1]).toEqual({ input: '@t1sfye', platform: 'tiktok' });
  });

  it('calls nami_download_log_summary with platform + username', async () => {
    const res = await downloadLogSummary('tiktok', 't1sfye');
    expect(res.total).toBe(198);
    expect(res.lastCheckedAt).toBe(1765500000);
    expect(res.lastResult).toBe('0 new');
    const call = vi.mocked(invoke).mock.calls.find((c) => c[0] === 'nami_download_log_summary');
    expect(call?.[1]).toEqual({ platform: 'tiktok', username: 't1sfye' });
  });

  it('calls nami_download_log_entries with paging, newest first', async () => {
    const entries = await downloadLogEntries('tiktok', 't1sfye', 50, 100);
    expect(entries.length).toBe(1);
    expect(entries[0].mediaId).toBe('7293847561029384756');
    expect(entries[0].mediaKind).toBe('video');
    const call = vi.mocked(invoke).mock.calls.find((c) => c[0] === 'nami_download_log_entries');
    expect(call?.[1]).toEqual({ platform: 'tiktok', username: 't1sfye', limit: 50, offset: 100 });
  });

  it('defaults download log entries to the first page of 50', async () => {
    await downloadLogEntries('instagram', 'creator');
    const calls = vi.mocked(invoke).mock.calls.filter((c) => c[0] === 'nami_download_log_entries');
    expect(calls[calls.length - 1]?.[1]).toEqual({
      platform: 'instagram',
      username: 'creator',
      limit: 50,
      offset: 0,
    });
  });

  it('calls nami_download_log_clear and returns the removed count', async () => {
    const removed = await downloadLogClear('tiktok', 't1sfye');
    expect(removed).toBe(198);
    const call = vi.mocked(invoke).mock.calls.find((c) => c[0] === 'nami_download_log_clear');
    expect(call?.[1]).toEqual({ platform: 'tiktok', username: 't1sfye' });
  });

  it('calls nami_download_log_export with no args and returns JSON', async () => {
    const json = await downloadLogExport();
    expect(JSON.parse(json).version).toBe(1);
    const call = vi.mocked(invoke).mock.calls.find((c) => c[0] === 'nami_download_log_export');
    expect(call?.[1]).toEqual({});
  });

  it('calls nami_download_log_import with the JSON and returns the count', async () => {
    const imported = await downloadLogImport('{"version":1,"entries":[]}');
    expect(imported).toBe(42);
    const call = vi.mocked(invoke).mock.calls.find((c) => c[0] === 'nami_download_log_import');
    expect(call?.[1]).toEqual({ json: '{"version":1,"entries":[]}' });
  });

  it('calls nami_save_app_settings with browserCookies', async () => {
    const res = await saveAppSettings('/downloads', null, 'chrome');
    expect(res).toBe('Settings saved successfully');
  });
});
