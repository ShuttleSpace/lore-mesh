import { WorkSchedulerExtensionAbility, workScheduler } from '@kit.BackgroundTasksKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { readConfig, runSync } from '../common/AutoSync';

const DOMAIN = 0x0000;
const TAG = 'LoreMeshSync';

export default class SyncWorkAbility extends WorkSchedulerExtensionAbility {
  onWorkStart(workInfo: workScheduler.WorkInfo): void {
    hilog.info(DOMAIN, TAG, 'WorkScheduler onWorkStart workId=%{public}d', workInfo.workId);
    const config = readConfig(this.context);
    if (!config.autoSync || config.repoPath.trim().length === 0) {
      hilog.info(DOMAIN, TAG, 'Automatic sync is disabled; skipping');
      return;
    }
    const status = runSync(this.context, config.repoPath);
    hilog.info(
      DOMAIN,
      TAG,
      'Background sync finished state=%{public}s message=%{public}s',
      status.state,
      status.message,
    );
  }

  onWorkStop(workInfo: workScheduler.WorkInfo): void {
    hilog.info(DOMAIN, TAG, 'WorkScheduler onWorkStop workId=%{public}d', workInfo.workId);
  }
}
