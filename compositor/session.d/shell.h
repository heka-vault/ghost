#pragma once
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

// Fixed install paths. The lab prefix is read only by the disposable lab build.
// This limits protocol exposure, not malicious code running as the same user.
static inline bool shell_program(pid_t pid, const char *path) {
    char proc[64], exe[4096], expected[4096];
    snprintf(proc, sizeof(proc), "/proc/%ld/exe", (long)pid);
    const char *prefix = "";
#ifdef GHOST_LAB
    prefix = getenv("GHOST_SHELL_PREFIX") ?: "";
#endif
    int n = snprintf(expected, sizeof(expected), "%s%s", prefix, path);
    ssize_t len = readlink(proc, exe, sizeof(exe));
    return n > 0 && (size_t)n < sizeof(expected) && len == n && !memcmp(exe, expected, n);
}
