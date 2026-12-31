import { fileIo } from '@kit.CoreFileKit';
import { workScheduler } from '@kit.BackgroundTasksKit';
import loHost from 'liblo_ohos.so';

export const BUNDLE_NAME: string = 'com.loremesh.ohos';
export const SYNC_WORK_ID: number = 5102;
export const SYNC_WORK_ABILITY: string = 'SyncWorkAbility';
export const SYNC_REPEAT_MS: number = 20 * 60 * 1000;

export interface AutoSyncConfig {
  repoPath: string;
  autoSync: boolean;
}

export interface AutoSyncStatus {
  state: string;
  message: string;
  updatedAt: number;
}

function configPath(context: Context): string {
  return `${context.filesDir}/autosync-config.json`;
}

function statusPath(context: Context): string {
  return `${context.filesDir}/autosync-status.json`;
}

export function syncHome(context: Context): string {
  return `${context.filesDir}/autosync-home`;
}

function readText(path: string): string {
  try {
    if (!fileIo.accessSync(path)) {
      return '';
    }
    return fileIo.readTextSync(path);
  } catch (_e) {
    return '';
  }
}

function writeText(path: string, text: string): void {
  const file = fileIo.openSync(
    path,
    fileIo.OpenMode.CREATE | fileIo.OpenMode.READ_WRITE | fileIo.OpenMode.TRUNC,
  );
  try {
    fileIo.writeSync(file.fd, text);
  } finally {
    fileIo.closeSync(file);
  }
}

export function readConfig(context: Context): AutoSyncConfig {
  const raw = readText(configPath(context));
  if (raw.length === 0) {
    return { repoPath: '', autoSync: false };
  }
  try {
    const parsed: AutoSyncConfig = JSON.parse(raw) as AutoSyncConfig;
    return {
      repoPath: typeof parsed.repoPath === 'string' ? parsed.repoPath : '',
      autoSync: parsed.autoSync === true,
    };
  } catch (_e) {
    return { repoPath: '', autoSync: false };
  }
}

export function writeConfig(context: Context, config: AutoSyncConfig): void {
  writeText(configPath(context), JSON.stringify(config));
}

export function readStatus(context: Context): AutoSyncStatus {
  const raw = readText(statusPath(context));
  if (raw.length === 0) {
    return { state: 'IDLE', message: 'No sync has run yet', updatedAt: 0 };
  }
  try {
    const parsed: AutoSyncStatus = JSON.parse(raw) as AutoSyncStatus;
    return {
      state: typeof parsed.state === 'string' ? parsed.state : 'IDLE',
      message: typeof parsed.message === 'string' ? parsed.message : '',
      updatedAt: typeof parsed.updatedAt === 'number' ? parsed.updatedAt : 0,
    };
  } catch (_e) {
    return { state: 'IDLE', message: 'No sync has run yet', updatedAt: 0 };
  }
}

export function writeStatus(context: Context, state: string, message: string): AutoSyncStatus {
  const status: AutoSyncStatus = {
    state: state,
    message: message.slice(0, 500),
    updatedAt: Date.now(),
  };
  writeText(statusPath(context), JSON.stringify(status));
  return status;
}

export function buildSyncWorkInfo(): workScheduler.WorkInfo {
  return {
    workId: SYNC_WORK_ID,
    bundleName: BUNDLE_NAME,
    abilityName: SYNC_WORK_ABILITY,
    networkType: workScheduler.NetworkType.NETWORK_TYPE_ANY,
    isRepeat: true,
    repeatCycleTime: SYNC_REPEAT_MS,
    isPersisted: true,
  };
}

export function scheduleSync(): void {
  const info = buildSyncWorkInfo();
  try {
    workScheduler.stopWork(info, true);
  } catch (_e) {
    // No existing work to replace.
  }
  workScheduler.startWork(info);
}

export function cancelSync(): void {
  const info = buildSyncWorkInfo();
  try {
    workScheduler.stopWork(info, true);
  } catch (_e) {
    // Work was not scheduled.
  }
}

export async function isScheduled(): Promise<boolean> {
  try {
    const work = await workScheduler.getWorkStatus(SYNC_WORK_ID);
    return work !== null && work !== undefined;
  } catch (_e) {
    return false;
  }
}

@Concurrent
export function syncRepoWorker(home: string, repoPath: string): string {
  return loHost.vcs(home, `@${repoPath} sync`);
}

export function completeSyncOutput(context: Context, output: string): AutoSyncStatus {
  if (output.includes('"ok":true')) {
    return writeStatus(context, 'SUCCEEDED', 'Repository synchronized');
  }
  return writeStatus(context, 'FAILED', `Sync returned an unexpected result: ${output.slice(-300)}`);
}

export function completeSyncError(context: Context, errorText: string): AutoSyncStatus {
  const lower = errorText.toLowerCase();
  const retryable = lower.includes('timeout') ||
    lower.includes('timed out') ||
    lower.includes('connection') ||
    lower.includes('network') ||
    lower.includes('unavailable') ||
    lower.includes('retry') ||
    lower.includes('temporarily');
  return writeStatus(context, retryable ? 'RETRYING' : 'FAILED', errorText);
}

export function runSync(context: Context, repoPath: string): AutoSyncStatus {
  const trimmed = repoPath.trim();
  if (trimmed.length === 0) {
    return writeStatus(context, 'FAILED', 'Repository path is empty');
  }
  const home = syncHome(context);
  try {
    fileIo.mkdirSync(home);
  } catch (_e) {
    // Directory already exists.
  }
  writeStatus(context, 'RUNNING', `Syncing ${trimmed}`);
  try {
    const output = syncRepoWorker(home, trimmed);
    return completeSyncOutput(context, output);
  } catch (err) {
    let text = '';
    try {
      const error = err as Error;
      text = error.message ? error.message : JSON.stringify(err);
    } catch (_e) {
      text = String(err);
    }
    return completeSyncError(context, text);
  }
}
