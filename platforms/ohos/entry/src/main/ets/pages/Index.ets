import loHost from 'liblo_ohos.so';
import { fileIo } from '@kit.CoreFileKit';

@Entry
@Component
struct Index {
  @State capabilities: string = '';
  @State smokeResult: string = 'Not run';

  aboutToAppear(): void {
    this.capabilities = loHost.getCapabilities();
  }

  runHostSmoke(): void {
    try {
      const context = getContext(this) as Context;
      const path: string = `${context.filesDir}/lo-napi-smoke.txt`;
      const payload = 'hello from ArkTS NAPI';
      const written: number = loHost.writeFile(path, payload);
      const readBack: string = loHost.readFile(path);
      fileIo.unlinkSync(path);
      this.smokeResult = written === payload.length && readBack === payload
        ? 'PASS' : `MISMATCH written=${written} read=${readBack}`;
    } catch (err) {
      this.smokeResult = `FAIL ${JSON.stringify(err)}`;
    }
  }

  build() {
    Column({ space: 12 }) {
      Text($r('app.string.bridge_title')).fontSize(22)
      Text(`capabilities: ${this.capabilities}`).fontSize(12)
      Button('Run NAPI host smoke').onClick(() => this.runHostSmoke())
      Text(`smoke: ${this.smokeResult}`)
    }.padding(24)
  }
}
