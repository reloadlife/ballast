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

// MARK: Verdicts
//
// `facts` is JSON: {"home", "temporary", "protected": [paths], "running":
// [{"name", "id", "pid", "path"}], "installed": [{"name", "id"}]}.
//
// An action is {"type": "remove" | "contents" | "emptyTrash" | "command" |
// "vacuum" | "uninstall"} with "command", or "owners" and "requiresReview",
// or "bundleId" and "data".
//
// A verdict comes back as {"level": "safe" | "quitFirst" | "caution" |
// "blocked", "reason", "app": {"name", "id", "pid", "path"} or absent}.

// The rules for one moment: these apps, these protected folders. May be used
// from several threads at once.
typedef struct BallastRules BallastRules;
int32_t ballast_rules_new(const char *facts, BallastRules **rules, char **error);
void ballast_rules_free(BallastRules *rules);

// Removing `path` entirely.
int32_t ballast_assess(const BallastRules *rules, const char *path, bool is_directory, char **verdict, char **error);
// Doing `action` to `path`.
int32_t ballast_assess_action(const BallastRules *rules, const char *path, const char *action, char **verdict, char **error);

// MARK: Reading an index
//
// `question` and the answer are JSON; see `Question` in src/read.rs.

// One reader per index. Calls on it take turns.
typedef struct BallastReader BallastReader;
int32_t ballast_reader_open(const char *index, bool is_startup, BallastReader **reader, char **error);
void ballast_reader_close(BallastReader *reader);
int32_t ballast_reader_ask(const BallastReader *reader, const char *question, char **answer, char **error);

// MARK: Cleaning

typedef struct BallastVerdict BallastVerdict;
#define BALLAST_SAFE 0
#define BALLAST_QUIT_FIRST 1
#define BALLAST_CAUTION 2
#define BALLAST_BLOCKED 3
// Answers a `judge` callback. The reason is copied. Not answering, or with a
// level that isn't one of these, blocks.
void ballast_verdict_set(BallastVerdict *verdict, int32_t level, const char *reason);

typedef struct {
    void *context;
    // Before each item, by its place in `items`; may be NULL.
    void (*next)(void *context, int64_t item);
    // After each item, its outcome as in `outcomes`: what went to the Trash
    // is known even if the engine fails later. May be NULL.
    void (*finished)(void *context, const char *outcome);
    // The app's own verdict on removing `path`; the stricter one stands.
    // `item` is -1 then, or the item about to be cleaned as a whole.
    // `minds_protection` is false for a folder that's only being emptied.
    void (*judge)(void *context, int64_t item, const char *path, bool is_directory, bool minds_protection,
                  BallastVerdict *verdict);
    // May be NULL.
    const BallastCancel *cancel;
} BallastCleaning;

// `items` is a JSON array of {"name", "path", "bytes", "action",
// "isDirectory", "level", "reason", "included"}. `options` is {"permanently",
// "kept": [paths], "roots": [app folders], "library", "staging",
// "stagingThreshold", "waitSeconds", "lookAgain", "log": {"path", "origin":
// "person" | "auto" | "agent"} or null}. With a log it's written while things
// happen, so they can be put back even if the process ends halfway.
// `outcomes` is {"outcomes": [{"item", "error", "note", "moves": [{"from",
// "to"}]}], "record": its id in the log, "problem": why the log stopped it},
// in order, without the items that weren't ready.
int32_t ballast_clean(const char *facts, const char *items, const char *options, const BallastCleaning *cleaning,
                      char **outcomes, char **error);

// Moves what a logged cleanup put in the Trash back where it was, and notes
// it in the log. Nothing is overwritten. `result` is {"restored": [{"from",
// "to"}], "problems": [a sentence for each that didn't come back]}.
int32_t ballast_put_back(const char *log, const char *record, char **result, char **error);

// MARK: Command line

// The app's own verdict on removing `path`, or on doing `action` to it when
// that isn't NULL; the stricter one stands. The rest is as for `judge`.
typedef void (*BallastOpinion)(const char *path, bool is_directory, bool minds_protection, const char *action,
                               BallastVerdict *verdict);

// Runs this process's arguments as the `ballast` command, and returns the
// code to exit with. Call it first thing, on the main thread: it takes the
// process over, and help or a mistake in the line exits from inside it.
int32_t ballast_command_line(BallastOpinion opinion);

#ifdef __cplusplus
}
#endif

#endif
