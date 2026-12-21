import type { Task } from './generated/openapi.js';
import { sleep } from './http.js';
import type { LoClient } from './client.js';

export interface TaskWaitOptions {
  pollMs?: number;
  timeoutMs?: number;
  signal?: AbortSignal;
  onStatus?: (task: Task) => void;
}

export class TaskHandle {
  private controller?: AbortController;
  private latest?: Task;

  constructor(readonly client: LoClient, readonly taskId: string) {}

  async query(signal?: AbortSignal): Promise<Task> {
    const task = await this.client.getTask(this.taskId, signal);
    this.latest = task;
    return task;
  }

  get lastKnown(): Task | undefined { return this.latest; }

  async wait(options: TaskWaitOptions = {}): Promise<Task> {
    const pollMs = options.pollMs ?? 50;
    const deadline = options.timeoutMs !== undefined ? Date.now() + options.timeoutMs : undefined;
    const controller = new AbortController();
    this.controller = controller;
    const signal = options.signal ? AbortSignal.any([options.signal, controller.signal]) : controller.signal;
    try {
      for (;;) {
        if (signal.aborted) throw signal.reason ?? new DOMException('Task wait aborted', 'AbortError');
        const task = await this.query(signal);
        options.onStatus?.(task);
        if (['COMPLETED', 'FAILED', 'CANCELLED', 'CANCELED'].includes(String(task.state).toUpperCase())) return task;
        if (deadline !== undefined && Date.now() >= deadline) throw new DOMException('Task wait timed out', 'TimeoutError');
        await sleep(pollMs, signal);
      }
    } finally {
      if (this.controller === controller) this.controller = undefined;
    }
  }

  async cancel(reason = 'task wait cancelled'): Promise<void> {
    this.controller?.abort(new DOMException(reason, 'AbortError'));
  }
}
