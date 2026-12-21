#include <jni.h>
#include <pthread.h>
#include <string.h>
#include <android/log.h>
#include "lo_public.h"
#define TAG "LoJni"
static void throw_java(JNIEnv *env, const char *cls, const char *msg) {
  jclass c = (*env)->FindClass(env, cls);
  if (c) (*env)->ThrowNew(env, c, msg ? msg : "Lo native error");
}
static jstring lo_string_to_jstring(JNIEnv *env, lo_string_t s) {
  jstring out = (*env)->NewStringUTF(env, s.ptr ? s.ptr : "");
  lo_string_free(&s);
  return out;
}
JNIEXPORT jint JNICALL Java_com_loremesh_loandroid_LoAndroid_nativeAbiVersion(JNIEnv *env, jobject o) {
  (void)env; (void)o; return (jint)lo_abi_version();
}
JNIEXPORT jstring JNICALL Java_com_loremesh_loandroid_LoAndroid_nativeContractVersion(JNIEnv *env, jobject o) {
  (void)o; return (*env)->NewStringUTF(env, lo_contract_version());
}
JNIEXPORT jlong JNICALL Java_com_loremesh_loandroid_LoAndroid_nativeCreateContext(JNIEnv *env, jobject o) {
  (void)o; lo_context_t *ctx = NULL;
  lo_status_t st = lo_context_create(&ctx);
  if (st != LO_STATUS_OK || !ctx) { throw_java(env, "java/lang/IllegalStateException", lo_last_error_message()); return 0; }
  return (jlong)(intptr_t)ctx;
}
JNIEXPORT void JNICALL Java_com_loremesh_loandroid_LoAndroid_nativeDestroyContext(JNIEnv *env, jobject o, jlong ctx) {
  (void)env; (void)o; if (ctx) lo_context_destroy((lo_context_t *)(intptr_t)ctx);
}
JNIEXPORT jstring JNICALL Java_com_loremesh_loandroid_LoAndroid_nativeCapabilities(JNIEnv *env, jobject o, jlong ctx) {
  (void)o; lo_string_t s = {0}; lo_status_t st = lo_context_capabilities((const lo_context_t *)(intptr_t)ctx, &s);
  if (st != LO_STATUS_OK) { throw_java(env, "java/lang/IllegalStateException", lo_last_error_message()); return NULL; }
  return lo_string_to_jstring(env, s);
}
JNIEXPORT jlong JNICALL Java_com_loremesh_loandroid_LoAndroid_nativeCreateTask(JNIEnv *env, jobject o, jlong ctx) {
  (void)o; lo_task_t *task = NULL; lo_status_t st = lo_task_create((lo_context_t *)(intptr_t)ctx, &task);
  if (st != LO_STATUS_OK || !task) { throw_java(env, "java/lang/IllegalStateException", lo_last_error_message()); return 0; }
  return (jlong)(intptr_t)task;
}
JNIEXPORT void JNICALL Java_com_loremesh_loandroid_LoAndroid_nativeTaskBegin(JNIEnv *env, jobject o, jlong task) {
  (void)o; lo_status_t st = lo_task_begin((lo_task_t *)(intptr_t)task);
  if (st != LO_STATUS_OK) throw_java(env, "java/lang/IllegalStateException", lo_last_error_message());
}
JNIEXPORT jint JNICALL Java_com_loremesh_loandroid_LoAndroid_nativeTaskCancel(JNIEnv *env, jobject o, jlong task) {
  (void)o; (void)env; return (jint)lo_task_cancel((lo_task_t *)(intptr_t)task);
}
JNIEXPORT jint JNICALL Java_com_loremesh_loandroid_LoAndroid_nativeTaskState(JNIEnv *env, jobject o, jlong task) {
  (void)o; uint8_t state = 255; lo_status_t st = lo_task_query((const lo_task_t *)(intptr_t)task, &state, 1);
  if (st != LO_STATUS_OK) { throw_java(env, "java/lang/IllegalArgumentException", lo_last_error_message()); return 255; }
  return (jint)state;
}
JNIEXPORT void JNICALL Java_com_loremesh_loandroid_LoAndroid_nativeTaskRelease(JNIEnv *env, jobject o, jlong task) {
  (void)env; (void)o; if (task) lo_task_release((lo_task_t *)(intptr_t)task);
}
typedef struct {
  pthread_mutex_t mu; pthread_cond_t cv; int done; int status; pthread_t cb_thread;
} AsyncState;
static void bg_cb(lo_task_t *task, lo_status_t status, void *user) {
  (void)task; AsyncState *s = (AsyncState *)user;
  pthread_mutex_lock(&s->mu); s->done = 1; s->status = (int)status; s->cb_thread = pthread_self(); pthread_cond_signal(&s->cv); pthread_mutex_unlock(&s->mu);
}
JNIEXPORT jint JNICALL Java_com_loremesh_loandroid_LoAndroid_nativeRunBackground(JNIEnv *env, jobject o, jlong task) {
  (void)o; AsyncState s; pthread_mutex_init(&s.mu, NULL); pthread_cond_init(&s.cv, NULL); s.done = 0; s.status = -1;
  pthread_t caller = pthread_self();
  lo_status_t st = lo_task_run((lo_task_t *)(intptr_t)task, bg_cb, &s, 1);
  if (st != LO_STATUS_OK) { throw_java(env, "java/lang/IllegalStateException", lo_last_error_message()); return -1; }
  pthread_mutex_lock(&s.mu); while (!s.done) pthread_cond_wait(&s.cv, &s.mu); pthread_mutex_unlock(&s.mu);
  int different = !pthread_equal(caller, s.cb_thread);
  pthread_mutex_destroy(&s.mu); pthread_cond_destroy(&s.cv);
  return different ? (s.status == LO_STATUS_OK ? 1 : -2) : 0;
}
