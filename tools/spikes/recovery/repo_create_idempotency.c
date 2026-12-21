#include "lore.h"
#include <stdio.h>
#include <string.h>
static int32_t done_status = -999;
static char done_message[512];
static void on_event(const lore_event_t *event, uint64_t ctx) {
    (void)ctx;
    if (event->tag == LORE_EVENT_COMPLETE) {
        done_status = event->complete.status;
        const lore_error_detail_t *e = &event->complete.error;
        if (e->message.string && e->message.length) {
            size_t n = e->message.length < sizeof(done_message)-1 ? e->message.length : sizeof(done_message)-1;
            memcpy(done_message, e->message.string, n); done_message[n] = 0;
        }
    }
}
static lore_string_t s(const char *p) { lore_string_t v; v.string = p; v.length = p ? strlen(p) : 0; return v; }
int main(int argc, char **argv) {
    if (argc != 5) { fprintf(stderr, "usage: %s <repo_dir> <url> <description> <id_hex>\n", argv[0]); return 2; }
    lore_global_args_t g; memset(&g, 0, sizeof(g));
    g.repository_path = s(argv[1]); g.working_directory = s(argv[1]); g.identity = s("local-user");
    lore_repository_create_args_t a; memset(&a, 0, sizeof(a));
    a.repository_url = s(argv[2]); a.description = s(argv[3]); a.id = s(argv[4]);
    lore_event_callback_config_t cb; memset(&cb, 0, sizeof(cb)); cb.func = on_event;
    int32_t rc = lore_repository_create(&g, &a, cb);
    printf("repository_create rc=%d complete_status=%d message=%s\n", rc, done_status, done_message);
    int32_t sd = lore_shutdown();
    printf("shutdown rc=%d\n", sd);
    return rc == 0 ? 0 : 1;
}
