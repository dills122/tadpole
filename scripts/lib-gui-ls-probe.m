// Scratch GUI run only (scripts/gui-update-run.sh `start`): a background-only probe app (LSBackgroundOnly, no window,
// no menu bar item) launched through LaunchServices BEFORE the scratch Tadpole app. It proves the scratch Info.plist's
// LSEnvironment reaches a LaunchServices launch, the same route Sparkle's relaunch uses, and that Foundation then sees
// the scratch home. It writes what it saw to GUIRUN_PROBE_OUT and exits. Compiled into the scratch root only.
#import <Foundation/Foundation.h>
#include <stdio.h>
#include <stdlib.h>

int main(void) {
    @autoreleasepool {
        const char *out = getenv("GUIRUN_PROBE_OUT");
        if (out == NULL || out[0] != '/') return 1;
        FILE *file = fopen(out, "w");
        if (file == NULL) return 1;
        const char *keys[] = {"CFFIXED_USER_HOME", "HOME", "TADPOLE_SOCKET", "TMPDIR", NULL};
        for (int i = 0; keys[i] != NULL; i++) {
            const char *value = getenv(keys[i]);
            fprintf(file, "%s=%s\n", keys[i], value ? value : "");
        }
        fprintf(file, "NSHomeDirectory=%s\n", NSHomeDirectory().fileSystemRepresentation);
        return fclose(file) == 0 ? 0 : 1;
    }
}
