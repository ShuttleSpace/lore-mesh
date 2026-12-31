import loHost from 'liblo_ohos.so';
import { fileIo } from '@kit.CoreFileKit';
import { taskpool } from '@kit.ArkTS';
import {
  AutoSyncConfig,
  AutoSyncStatus,
  cancelSync,
  completeSyncError,
  completeSyncOutput,
  isScheduled,
  readConfig,
  readStatus,
  scheduleSync,
  syncHome,
  syncRepoWorker,
  writeConfig,
  writeStatus
} from '../common/AutoSync';

function writeText(path: string, text: string): void {
  const file = fileIo.openSync(path, fileIo.OpenMode.CREATE | fileIo.OpenMode.READ_WRITE | fileIo.OpenMode.TRUNC);
  try { fileIo.writeSync(file.fd, text); } finally { fileIo.closeSync(file); }
}

function readText(path: string): string {
  return fileIo.readTextSync(path);
}

function rmrf(path: string): void {
  try {
    if (!fileIo.accessSync(path)) { return; }
    const stat = fileIo.statSync(path);
    if (stat.isDirectory()) {
      const names: string[] = fileIo.listFileSync(path);
      for (const name of names) { rmrf(`${path}/${name}`); }
      fileIo.rmdirSync(path);
    } else {
      fileIo.unlinkSync(path);
    }
  } catch (_e) {}
}

@Entry
@Component
struct Index {
  @State capabilities: string = '';
  @State smokeResult: string = 'Not run';
  @State serverUrl: string = '';
  @State vcsResult: string = 'Not run';
  @State repoPath: string = '';
  @State autoSync: boolean = false;
  @State busy: boolean = false;
  @State syncState: string = 'IDLE';
  @State syncMessage: string = 'No sync has run yet';
  @State syncUpdatedAt: number = 0;
  @State scheduled: boolean = false;

  aboutToAppear(): void {
    this.capabilities = loHost.getCapabilities();
    const context = getContext(this) as Context;
    const config = readConfig(context);
    this.repoPath = config.repoPath;
    this.autoSync = config.autoSync;
    this.refreshSyncState();
    this.refreshSchedule();
  }

  onPageShow(): void {
    this.refreshSyncState();
    this.refreshSchedule();
  }

  private applyStatus(status: AutoSyncStatus): void {
    this.syncState = status.state;
    this.syncMessage = status.message;
    this.syncUpdatedAt = status.updatedAt;
  }

  private refreshSyncState(): void {
    this.applyStatus(readStatus(getContext(this) as Context));
  }

  private refreshSchedule(): void {
    isScheduled().then((value: boolean) => {
      this.scheduled = value;
    });
  }

  private formatTimestamp(ms: number): string {
    if (ms <= 0) {
      return 'never';
    }
    try {
      return new Date(ms).toISOString();
    } catch (_e) {
      return 'unknown';
    }
  }

  private errorText(err: Object): string {
    try {
      const error = err as Error;
      if (error !== null && error !== undefined && error.message) {
        return error.message;
      }
      return JSON.stringify(err);
    } catch (_e) {
      return String(err);
    }
  }

  saveAndSchedule(): void {
    const context = getContext(this) as Context;
    const config: AutoSyncConfig = {
      repoPath: this.repoPath.trim(),
      autoSync: this.autoSync
    };
    writeConfig(context, config);
    if (this.autoSync) {
      try {
        scheduleSync();
        this.scheduled = true;
        this.applyStatus(writeStatus(context, 'IDLE', 'Automatic sync scheduled'));
      } catch (err) {
        this.scheduled = false;
        this.applyStatus(writeStatus(
          context,
          'FAILED',
          `WorkScheduler rejected scheduling: ${this.errorText(err)}`
        ));
      }
    } else {
      cancelSync();
      this.scheduled = false;
      this.applyStatus(writeStatus(context, 'IDLE', 'Automatic sync disabled'));
    }
    this.refreshSchedule();
  }

  syncNow(): void {
    if (this.busy) {
      return;
    }
    const context = getContext(this) as Context;
    const repo = this.repoPath.trim();
    const config: AutoSyncConfig = { repoPath: repo, autoSync: this.autoSync };
    writeConfig(context, config);
    if (repo.length === 0) {
      this.applyStatus(writeStatus(context, 'FAILED', 'Repository path is empty'));
      return;
    }
    const home = syncHome(context);
    try { fileIo.mkdirSync(home); } catch (_e) {}
    this.busy = true;
    this.applyStatus(writeStatus(context, 'RUNNING', `Syncing ${repo}`));
    const task = new taskpool.Task(syncRepoWorker, home, repo);
    taskpool.execute(task).then((result: Object) => {
      this.applyStatus(completeSyncOutput(context, result as string));
      this.busy = false;
    }).catch((err: Object) => {
      this.applyStatus(completeSyncError(context, this.errorText(err)));
      this.busy = false;
    });
  }

  runHostSmoke(): void {
    try {
      const context = getContext(this) as Context;
      const path: string = `${context.filesDir}/lo-napi-smoke.txt`;
      const payload: string = 'hello from ArkTS NAPI';
      const written: number = loHost.writeFile(path, payload);
      const readBack: string = loHost.readFile(path);
      fileIo.unlinkSync(path);
      this.smokeResult = written === payload.length && readBack === payload
        ? 'PASS' : `MISMATCH written=${written} read=${readBack}`;
    } catch (err) {
      this.smokeResult = `FAIL ${JSON.stringify(err)}`;
    }
  }

  runVcsSmoke(): void {
    let step = 'start';
    try {
      const url: string = this.serverUrl.trim();
      if (!url.startsWith('grpc://')) {
        this.vcsResult = 'FAIL serverUrl must start with grpc://';
        return;
      }
      const context = getContext(this) as Context;
      const home: string = `${context.filesDir}/lo-vcs`;
      const repo: string = `${home}/repo`;
      const clone: string = `${home}/clone`;
      step = 'mkdir';
      try { fileIo.mkdirSync(home); } catch (_e) {}
      step = 'cleanup';
      rmrf(repo); rmrf(clone);
      step = 'init';
      const first: string = loHost.vcs(home, `init ${url} ${repo}`);
      if (!first.includes('"ok":true')) { this.vcsResult = `FAIL init ${first.slice(-300)}`; return; }
      step = 'write-seed';
      writeText(`${repo}/ohos.txt`, 'ohos-client-seed\n');
      step = 'seed-cmds';
      const second: string = loHost.vcs(home, [
        'stage ohos.txt', 'commit "ohos seed"', 'push', `clone ${url} ${clone}`
      ].join('\n'));
      if (!second.includes('"ok":true')) { this.vcsResult = `FAIL seed ${second.slice(-300)}`; return; }
      step = 'write-clone';
      writeText(`${clone}/clone.txt`, 'from-cloned-ohos\n');
      step = 'sync-cmds';
      const third: string = loHost.vcs(home, [
        `@${clone} stage clone.txt`, `@${clone} commit "ohos cloned change"`, `@${clone} push`,
        'sync', 'log'
      ].join('\n'));
      step = 'verify';
      const synced: string = readText(`${repo}/clone.txt`);
      const pass: boolean = third.includes('"ok":true') && third.includes('ohos cloned change') &&
        synced === 'from-cloned-ohos\n';
      this.vcsResult = pass ? 'PASS' : `FAIL sync ${third.slice(-300)} content=${synced}`;
    } catch (err) {
      let msg = '';
      try { msg = (err as Error).message ? (err as Error).message : JSON.stringify(err); } catch (_e) { msg = String(err); }
      this.vcsResult = `FAIL@${step} ${msg}`;
    }
  }

  build() {
    Scroll() {
      Column({ space: 10 }) {
        Text($r('app.string.bridge_title')).fontSize(22)
        Text(`capabilities: ${this.capabilities}`).fontSize(11)

        Text('Mobile automatic sync').fontSize(18).fontWeight(FontWeight.Medium)
        Text('Repository path').fontSize(14)
        TextInput({ placeholder: '/path/to/repository', text: this.repoPath })
          .id('repo_path_input')
          .onChange((value: string) => { this.repoPath = value; })
        Row() {
          Text('Enable automatic sync').fontSize(14)
          Toggle({ type: ToggleType.Switch, isOn: this.autoSync })
            .id('enable_auto_sync')
            .onChange((isOn: boolean) => { this.autoSync = isOn; })
        }
        .width('100%')
        .justifyContent(FlexAlign.SpaceBetween)
        Button('Save and schedule')
          .id('save_schedule_button')
          .width('100%')
          .onClick(() => { this.saveAndSchedule(); })
        Button(this.busy ? 'Syncing...' : 'Sync now')
          .id('sync_now_button')
          .width('100%')
          .enabled(!this.busy)
          .onClick(() => { this.syncNow(); })
        Text(`sync: ${this.syncState}`).id('sync_status').fontSize(16)
        Text(`${this.syncMessage} · updated ${this.formatTimestamp(this.syncUpdatedAt)}`)
          .id('sync_detail')
          .fontSize(12)
        Text(`background schedule: ${this.scheduled ? 'SCHEDULED (WorkScheduler workId 5102)' : 'NOT SCHEDULED'}`)
          .id('sync_schedule')
          .fontSize(12)

        Divider()
        Button('Run NAPI host smoke').onClick(() => this.runHostSmoke())
        Text(`smoke: ${this.smokeResult}`)
        TextInput({ placeholder: 'grpc://host:port/repo', text: this.serverUrl })
          .onChange((value: string) => { this.serverUrl = value })
        Button('Run OHOS VCS sync smoke').onClick(() => this.runVcsSmoke())
        Text(`vcs: ${this.vcsResult}`)
      }
      .padding(20)
      .width('100%')
    }
    .width('100%')
    .height('100%')
  }
}
