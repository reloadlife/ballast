// Ballast's Rust engine for Swift. Written by hand; keep it in step with
// rust/crates/ballast-ffi/src.
//
// - Text is UTF-8 and ends in a NUL. What goes in is only read during the
//   call. What comes out belongs to the caller: `ballast_string_free` it.
// - A call returns one of the codes below. Anything but BALLAST_OK also puts
//   a message in `*error`; `error` may be NULL.
// - Callbacks run during the call, on any thread, and what they're handed is
//   gone once they return.
// - Nothing unwinds out of a call: a bug in the engine is BALLAST_PANICKED.

#ifndef BALLAST_H
#define BALLAST_H

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define BALLAST_OK 0
#define BALLAST_CANCELLED 1
// The message is the reason alone: "there is no index yet".
#define BALLAST_NEEDS_FULL_SCAN 2
// The message is the volume's name.
#define BALLAST_VOLUME_GONE 3
#define BALLAST_BUSY 4
// The index itself: SQLite's own message.
#define BALLAST_INDEX_FAILED 5
#define BALLAST_FAILED 6
#define BALLAST_BAD_ARGUMENT 7
#define BALLAST_PANICKED 8

void ballast_string_free(char *text);

// The version of the SQLite this library calls. The same pointer as the
// app's own `sqlite3_libversion()`, or there are two copies in the process,
// which can corrupt a database both have open.
const char *ballast_sqlite_version(void);

// MARK: Jobs

// Asks a running job to stop, from any thread. Free it once no job uses it.
typedef struct BallastCancel BallastCancel;
BallastCancel *ballast_cancel_new(void);
void ballast_cancel_set(const BallastCancel *cancel);
void ballast_cancel_free(BallastCancel *cancel);

typedef struct {
    const char *title;
    // The rest is only meaningful while folders are being measured.
    bool is_walking;
    const char *path;
    uint64_t folders;
    uint64_t files;
    int64_t bytes;
} BallastProgress;

typedef struct {
    void *context;
    // A few times a second; may be NULL.
    void (*report)(void *context, const BallastProgress *progress);
    // May be NULL.
    const BallastCancel *cancel;
    // How long to wait for another process that is writing the index.
    double wait_seconds;
} BallastJob;

// MARK: Scanning
//
// `target` is JSON: {"index", "root", "device", "excluded": [index paths],
// "volume": {"id", "name", "path", "format", "isReadOnly", "isJournaled",
// "isRemovable", "total", "free"} or null for the startup disk}.

int32_t ballast_full_scan(const char *target, const BallastJob *job, int64_t *folders, char **error);
int32_t ballast_update(const char *target, const BallastJob *job, int64_t *folders, char **error);
// `folders` is a JSON array of index paths.
int32_t ballast_rescan(const char *target, const char *folders, const char *title, const BallastJob *job, char **error);
// `results` is JSON: [{"path", "nodes": [what `--admin-scan` measured]}].
int32_t ballast_graft(const char *target, const char *results, const BallastJob *job, char **error);

#ifdef __cplusplus
}
#endif

#endif
