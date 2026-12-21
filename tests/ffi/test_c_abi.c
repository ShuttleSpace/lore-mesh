#include "lo_public.h"
#include <assert.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static volatile int sync_called = 0;
static volatile int async_called = 0;
static volatile int async_done = 0;
static pthread_t caller_thread;
static pthread_t callback_thread;

static void sync_cb(lo_task_t *task, lo_status_t status, void *user) {
  (void)task; (void)user;
  assert(status == LO_STATUS_OK);
  sync_called = 1;
}

static void async_cb(lo_task_t *task, lo_status_t status, void *user) {
  (void)task;
  assert(status == LO_STATUS_OK);
  callback_thread = pthread_self();
  async_called = (int)(intptr_t)user;
  async_done = 1;
}

int main(void) {
  assert(lo_abi_version() == LO_ABI_VERSION);
  assert(strcmp(lo_contract_version(), LO_CONTRACT_VERSION) == 0);
  assert(strlen(lo_last_error_message()) >= 0);

  assert(lo_context_create(NULL) == LO_STATUS_INVALID_ARGUMENT);
  lo_context_t *ctx = NULL;
  assert(lo_context_create(&ctx) == LO_STATUS_OK);
  assert(ctx != NULL);

  lo_string_t caps = {0};
  assert(lo_context_capabilities(ctx, &caps) == LO_STATUS_OK);
  assert(caps.ptr != NULL && caps.len > 0);
  assert(strstr(caps.ptr, "\"abi_version\":1") != NULL);
  lo_string_free(&caps);
  assert(caps.ptr == NULL && caps.len == 0);
  lo_string_free(&caps);

  lo_task_t *task = NULL;
  assert(lo_task_create(NULL, &task) == LO_STATUS_NOT_FOUND);
  assert(lo_task_create(ctx, &task) == LO_STATUS_OK);
  uint8_t state = LO_TASK_STATE_UNKNOWN;
  assert(lo_task_query(task, NULL, 1) == LO_STATUS_INVALID_ARGUMENT);
  assert(lo_task_query(task, &state, 0) == LO_STATUS_INVALID_ARGUMENT);
  assert(lo_task_query(task, &state, 1) == LO_STATUS_OK);
  assert(state == LO_TASK_CREATED);

  assert(lo_task_run(task, sync_cb, NULL, 0) == LO_STATUS_OK);
  assert(sync_called == 1);
  assert(lo_task_query(task, &state, 1) == LO_STATUS_OK);
  assert(state == LO_TASK_COMPLETED);

  lo_task_t *async_task = NULL;
  assert(lo_task_create(ctx, &async_task) == LO_STATUS_OK);
  caller_thread = pthread_self();
  assert(lo_task_run(async_task, async_cb, (void *)(intptr_t)7, 1) == LO_STATUS_OK);
  for (int i = 0; i < 100 && !async_done; i++) usleep(1000);
  assert(async_done == 1 && async_called == 7);
  assert(!pthread_equal(caller_thread, callback_thread));
  assert(lo_task_query(async_task, &state, 1) == LO_STATUS_OK);
  assert(state == LO_TASK_COMPLETED);

  lo_task_t *cancel_task = NULL;
  assert(lo_task_create(ctx, &cancel_task) == LO_STATUS_OK);
  assert(lo_task_cancel(cancel_task) == LO_STATUS_OK);
  assert(lo_task_query(cancel_task, &state, 1) == LO_STATUS_OK);
  assert(state == LO_TASK_CANCELLED);
  assert(lo_task_release(cancel_task) == LO_STATUS_OK);
  assert(lo_task_release(cancel_task) == LO_STATUS_OK);
  assert(lo_task_cancel(cancel_task) == LO_STATUS_NOT_FOUND);

  assert(lo_task_release(task) == LO_STATUS_OK);
  assert(lo_task_release(async_task) == LO_STATUS_OK);
  lo_context_destroy(ctx);
  lo_context_destroy(ctx);
  assert(lo_task_create(ctx, &task) == LO_STATUS_NOT_FOUND);
  puts("ffi-c-abi: all assertions passed");
  return 0;
}
