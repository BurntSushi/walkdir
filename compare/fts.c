#define _GNU_SOURCE
#include <errno.h>
#include <fts.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int main(int argc, char **argv) {
    if (argc > 2) {
        fprintf(stderr, "Usage: %s [root]\n", argv[0]);
        return EXIT_FAILURE;
    }

    char *roots[] = { argc == 2 ? argv[1] : ".", NULL };
    int flags = FTS_PHYSICAL | FTS_XDEV | FTS_CWDFD
                | FTS_DEFER_STAT | FTS_NOSTAT;
    FTS *tree = fts_open(roots, flags, NULL);
    if (tree == NULL) {
        perror("fts_open");
        return EXIT_FAILURE;
    }

    int status = EXIT_SUCCESS;
    for (;;) {
        errno = 0;
        FTSENT *entry = fts_read(tree);
        if (entry == NULL) {
            if (errno != 0) {
                perror("fts_read");
                status = EXIT_FAILURE;
            }
            break;
        }

        switch (entry->fts_info) {
        case FTS_DP:
            continue;
        case FTS_ERR:
        case FTS_DNR:
        case FTS_NS:
        case FTS_DC:
            fprintf(stderr, "%s: %s\n", entry->fts_path,
                    strerror(entry->fts_errno ? entry->fts_errno : EIO));
            status = EXIT_FAILURE;
            continue;
        default:
            if (puts(entry->fts_path) == EOF) {
                perror("stdout");
                status = EXIT_FAILURE;
            } else {
                continue;
            }
            break;
        }
        if (puts(entry->fts_path) == EOF) {
            perror("stdout");
            status = EXIT_FAILURE;
            break;
        }
    }

    if (fts_close(tree) == -1) {
        perror("fts_close");
        status = EXIT_FAILURE;
    }
    if (fflush(stdout) == EOF) {
        perror("stdout");
        status = EXIT_FAILURE;
    }
    return status;
}
