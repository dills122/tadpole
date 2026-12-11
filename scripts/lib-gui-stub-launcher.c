// Scratch GUI run only (scripts/gui-update-run.sh): the `Contents/Helpers/tadpole` of the SCRATCH app bundle.
// A Mach-O so the bundle can be signed normally; it runs the sealed stub script next to it, never a real setup.
// It is compiled into the scratch root by `prepare` and never shipped.
#include <limits.h>
#include <mach-o/dyld.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char **argv) {
    char raw[PATH_MAX];
    char real[PATH_MAX];
    char script[PATH_MAX];
    uint32_t size = sizeof raw;
    if (_NSGetExecutablePath(raw, &size) != 0 || realpath(raw, real) == NULL) return 70;
    // .../Tadpole.app/Contents/Helpers/tadpole -> .../Tadpole.app/Contents
    for (int i = 0; i < 2; i++) {
        char *slash = strrchr(real, '/');
        if (slash == NULL) return 70;
        *slash = '\0';
    }
    if (snprintf(script, sizeof script, "%s/Resources/guirun-tadpole-stub.sh", real) >= (int)sizeof script) return 70;
    char **args = calloc((size_t)argc + 2, sizeof *args);
    if (args == NULL) return 70;
    args[0] = "/bin/bash";
    args[1] = script;
    for (int i = 1; i < argc; i++) args[i + 1] = argv[i];
    execv("/bin/bash", args);
    return 71;
}
