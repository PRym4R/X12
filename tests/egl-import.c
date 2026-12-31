#include "../crates/server/src/egl.h"
#include <stdio.h>
#include <string.h>

int main(int argc, char **argv) {
    if (argc == 3 && !strcmp(argv[1], "--native-fence"))
        return x12_egl_check_native(argv[2]);
    if (argc != 2) {
        fprintf(stderr, "usage: %s --software | [--native-fence] /dev/dri/renderD128\n", argv[0]);
        return 2;
    }
    return x12_egl_check(!strcmp(argv[1], "--software") ? NULL : argv[1]);
}
