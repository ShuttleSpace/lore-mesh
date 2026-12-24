import loHost from 'liblo_ohos.so';
import { fileIo } from '@kit.CoreFileKit';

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

  aboutToAppear(): void {
    this.capabilities = loHost.getCapabilities();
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
    Column({ space: 12 }) {
      Text($r('app.string.bridge_title')).fontSize(22)
      Text(`capabilities: ${this.capabilities}`).fontSize(12)
      Button('Run NAPI host smoke').onClick(() => this.runHostSmoke())
      Text(`smoke: ${this.smokeResult}`)
      TextInput({ placeholder: 'grpc://host:port/repo', text: this.serverUrl })
        .onChange((value: string) => { this.serverUrl = value })
      Button('Run OHOS VCS sync smoke').onClick(() => this.runVcsSmoke())
      Text(`vcs: ${this.vcsResult}`)
    }.padding(24)
  }
}
