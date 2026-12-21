/* Lo public C ABI contract (single source of truth for the C ABI).
 * ABI version: 1
 * Compatibility policy: additive symbols/minor versions only; any breaking
 * change requires a new major ABI version. Rust layout is never exposed.
 */
#ifndef LO_PUBLIC_H
#define LO_PUBLIC_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define LO_ABI_VERSION 1u
#define LO_CONTRACT_VERSION "1.0.0"
#define LO_TASK_STATE_UNKNOWN 255u

typedef struct lo_context lo_context_t;
typedef struct lo_task lo_task_t;

typedef struct lo_slice {
  const uint8_t *ptr;
  size_t len;
} lo_slice_t;

typedef struct lo_string {
  char *ptr;
  size_t len;
} lo_string_t;

typedef enum lo_status {
  LO_STATUS_OK = 0,
  LO_STATUS_INVALID_ARGUMENT = 1,
  LO_STATUS_CONFLICT = 2,
  LO_STATUS_UNSUPPORTED = 3,
  LO_STATUS_OUTCOME_UNKNOWN = 4,
  LO_STATUS_INTERNAL = 5,
  LO_STATUS_NOT_FOUND = 6,
  LO_STATUS_BUSY = 7
} lo_status_t;

/* Task state byte compatibility mapping. Unknown never silently maps to Created. */
typedef enum lo_task_state_code {
  LO_TASK_CREATED = 0,
  LO_TASK_VALIDATING = 1,
  LO_TASK_PLANNED = 2,
  LO_TASK_RUNNING = 3,
  LO_TASK_PAUSE_REQUESTED = 4,
  LO_TASK_PAUSED = 5,
  LO_TASK_CANCEL_REQUESTED = 6,
  LO_TASK_CANCELLED = 7,
  LO_TASK_FAILED_RETRYABLE = 8,
  LO_TASK_FAILED_PERMANENT = 9,
  LO_TASK_PARTIAL_SUCCESS = 10,
  LO_TASK_OUTCOME_UNKNOWN = 11,
  LO_TASK_COMPLETED = 12,
  LO_TASK_REJECTED = 13,
  LO_TASK_EXPIRED = 14
} lo_task_state_code_t;

/* Completion callback; invoked on a worker thread for async runs. The task
 * handle is borrowed for the duration of the callback. */
typedef void (*lo_task_callback_t)(lo_task_t *task, lo_status_t status, void *user_data);

uint32_t lo_abi_version(void);
const char *lo_contract_version(void);
const char *lo_last_error_message(void);

/* Opaque lifecycle. Destroy/release are idempotent for a known handle id. */
lo_status_t lo_context_create(lo_context_t **out);
void lo_context_destroy(lo_context_t *ctx);
lo_status_t lo_context_capabilities(const lo_context_t *ctx, lo_string_t *out_json);
void lo_string_free(lo_string_t *value);

lo_status_t lo_task_create(lo_context_t *ctx, lo_task_t **out);
lo_status_t lo_task_begin(lo_task_t *task);
lo_status_t lo_task_complete(lo_task_t *task);
lo_status_t lo_task_cancel(lo_task_t *task);
lo_status_t lo_task_query(const lo_task_t *task, uint8_t *out_state, size_t out_len);
lo_status_t lo_task_retain(lo_task_t *task);
lo_status_t lo_task_release(lo_task_t *task);

/* Runs a task to completion. background=0 invokes callback synchronously on the
 * caller thread; background=1 invokes it on a worker thread. Callback panics
 * are caught and mapped to LO_STATUS_INTERNAL. */
lo_status_t lo_task_run(lo_task_t *task, lo_task_callback_t callback, void *user_data, uint8_t background);

#ifdef __cplusplus
}
#endif
#endif
