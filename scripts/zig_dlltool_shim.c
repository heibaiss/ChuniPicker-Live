#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void append_quoted(char **buf, size_t *cap, size_t *len, const char *arg) {
    size_t alen = strlen(arg);
    int need_quote = (alen == 0);
    for (size_t i = 0; i < alen; i++) {
        if (arg[i] == ' ' || arg[i] == '\t' || arg[i] == '"') {
            need_quote = 1;
            break;
        }
    }
    size_t needed = *len + alen * 2 + 8;
    if (needed > *cap) {
        size_t new_cap = needed * 2;
        char *nb = (char *)realloc(*buf, new_cap);
        if (!nb) exit(1);
        *buf = nb;
        *cap = new_cap;
    }
    if (*len > 0) {
        (*buf)[(*len)++] = ' ';
    }
    if (!need_quote) {
        memcpy(*buf + *len, arg, alen);
        *len += alen;
    } else {
        (*buf)[(*len)++] = '"';
        size_t backslashes = 0;
        for (size_t i = 0; i < alen; i++) {
            if (arg[i] == '\\') {
                backslashes++;
            } else if (arg[i] == '"') {
                for (size_t b = 0; b < backslashes * 2 + 1; b++) (*buf)[(*len)++] = '\\';
                (*buf)[(*len)++] = '"';
                backslashes = 0;
            } else {
                for (size_t b = 0; b < backslashes; b++) (*buf)[(*len)++] = '\\';
                backslashes = 0;
                (*buf)[(*len)++] = arg[i];
            }
        }
        for (size_t b = 0; b < backslashes * 2; b++) (*buf)[(*len)++] = '\\';
        (*buf)[(*len)++] = '"';
    }
    (*buf)[*len] = '\0';
}

int main(int argc, char **argv) {
    size_t cap = 4096, len = 0;
    char *cmd = (char *)malloc(cap);
    if (!cmd) return 1;
    cmd[0] = '\0';

    append_quoted(&cmd, &cap, &len, "zig");
    append_quoted(&cmd, &cap, &len, "dlltool");
    for (int i = 1; i < argc; i++) {
        append_quoted(&cmd, &cap, &len, argv[i]);
    }

    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    ZeroMemory(&si, sizeof(si));
    ZeroMemory(&pi, sizeof(pi));
    si.cb = sizeof(si);

    if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        fprintf(stderr, "zig_dlltool_shim: CreateProcess failed (%lu)\n", GetLastError());
        free(cmd);
        return 1;
    }
    WaitForSingleObject(pi.hProcess, INFINITE);
    DWORD exit_code = 1;
    GetExitCodeProcess(pi.hProcess, &exit_code);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
    free(cmd);
    return (int)exit_code;
}
