#include "lore.h"
#include <stdio.h>
int main(void) {
    printf("LORE_INTERFACE_VERSION=%s\n", LORE_INTERFACE_VERSION);
    printf("lore_version=%s\n", lore_version());
    printf("thread_limit_rc=%d\n", lore_set_thread_limit(2));
    printf("shutdown_rc=%d\n", lore_shutdown());
    return 0;
}
