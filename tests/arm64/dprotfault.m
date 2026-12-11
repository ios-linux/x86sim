// tests/arm64/dprotfault.m (GitHub issue #264): open_dprotected_np and its openat / guarded forms with a path that is
// no readable pointer. XNU's copyin answers EFAULT; Darling reads the path in user space, so the call faulted inside the
// thunk's native code, where the guest's SIGSEGV handler can change nothing: a handler that returns (as a Unity
// player's does) had the access retried, and the process hung. Here a fault during a call ends the process with 70.
// Also: the same calls with a real path still open the file (openat_dprotected_np was missing: ENOSYS), and
// Foundation's protected writes (NSDataWritingFileProtection*, NSFileProtectionKey), which reach these calls, work.
// `dprotfault.sim thunkfault`: stat() of path 0xca, whose fault is still taken in the thunk (only the open forms above
// check the path): the translator log's line for it names the thunk's arguments and the guest's lr and frames; the
// handler exits 71. `dprotfault.sim real`: only the checks with real paths.
// Prints one line per check; "BAD" lines are differences. Exit status: the number of BAD lines.
#import <Foundation/Foundation.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

extern int open_dprotected_np(const char *, int, int, int, ...);
extern int openat_dprotected_np(int, const char *, int, int, int, ...);
extern int __open_dprotected_np(const char *, int, int, int, int);
typedef uint64_t guardid_t;
extern int guarded_open_np(const char *, const guardid_t *, unsigned, int, ...);
extern int guarded_open_dprotected_np(const char *, const guardid_t *, unsigned, int, int, int, ...);
extern int guarded_close_np(int, const guardid_t *);
#define GUARD_CLOSE (1u << 0)
#define GUARD_DUP (1u << 1)

static const char *volatile cur = "?";
static int exit_code = 70;
static void on_fault(int s) {
    char m[160];
    int n = snprintf(m, sizeof m, "BAD signal %d inside %s (XNU: EFAULT, no signal)\n", s, cur);
    write(1, m, n);
    _exit(exit_code);
}
static int bad;
#define CHECK(ok, ...) do { printf("%s ", (ok) ? "ok " : "BAD"); printf(__VA_ARGS__); printf("\n"); fflush(stdout); if (!(ok)) bad++; } while (0)
#define EXPECT_EFAULT(name, call) do { cur = name; errno = 0; int r_ = (call); int e_ = errno; \
    CHECK(r_ == -1 && e_ == EFAULT, "%s(0xca) -> %d errno %d (XNU: -1 EFAULT)", name, r_, e_); if (r_ >= 0) close(r_); } while (0)

int main(int argc, char **argv) {
    struct sigaction sa;
    memset(&sa, 0, sizeof sa);
    sa.sa_handler = on_fault;
    sigaction(SIGSEGV, &sa, 0);
    sigaction(SIGBUS, &sa, 0);
    const char *bogus = (const char *)0xca;
    if (argc > 1 && strcmp(argv[1], "thunkfault") == 0) {
        exit_code = 71;
        struct stat st;
        cur = "stat";
        int r = stat(bogus, &st);
        printf("stat(0xca) -> %d errno %d\n", r, errno);
        return 0;
    }
    guardid_t g = 0x264;
    if (!(argc > 1 && strcmp(argv[1], "real") == 0)) {  // `real`: only the calls with real paths
        EXPECT_EFAULT("open_dprotected_np", open_dprotected_np(bogus, O_RDWR | O_CREAT, 3, 0, 0644));
        EXPECT_EFAULT("__open_dprotected_np", __open_dprotected_np(bogus, O_RDWR | O_CREAT, 3, 0, 0644));
        EXPECT_EFAULT("openat_dprotected_np", openat_dprotected_np(AT_FDCWD, bogus, O_RDWR | O_CREAT, 3, 0, 0644));
        EXPECT_EFAULT("guarded_open_np", guarded_open_np(bogus, &g, GUARD_CLOSE | GUARD_DUP, O_RDWR | O_CREAT, 0644));
        EXPECT_EFAULT("guarded_open_dprotected_np",
                      guarded_open_dprotected_np(bogus, &g, GUARD_CLOSE | GUARD_DUP, O_RDWR | O_CREAT, 3, 0, 0644));
    }

    // a real path: the file is created and written (class 3: NSFileProtectionCompleteUntilFirstUserAuthentication)
    char path[] = "/tmp/dprotfault.XXXXXX";
    int t = mkstemp(path);
    close(t);
    unlink(path);
    cur = "open_dprotected_np (real path)";
    int fd = open_dprotected_np(path, O_RDWR | O_CREAT | O_EXCL, 3, 0, 0644);
    CHECK(fd >= 0 && write(fd, "264", 3) == 3, "open_dprotected_np(%s, O_CREAT|O_EXCL, class 3) -> %d errno %d", path, fd,
          fd < 0 ? errno : 0);
    if (fd >= 0) close(fd);
    cur = "openat_dprotected_np (real path)";
    fd = openat_dprotected_np(AT_FDCWD, path, O_RDONLY, 3, 0);
    char b[4] = {0};
    CHECK(fd >= 0 && read(fd, b, 3) == 3 && memcmp(b, "264", 3) == 0, "openat_dprotected_np(AT_FDCWD, %s) reads it back -> %d", path, fd);
    if (fd >= 0) close(fd);
    unlink(path);
    cur = "openat_dprotected_np (O_CREAT)";
    fd = openat_dprotected_np(AT_FDCWD, path, O_RDWR | O_CREAT | O_EXCL, 3, 0, 0640);
    struct stat st = {0};
    CHECK(fd >= 0 && fstat(fd, &st) == 0 && (st.st_mode & 0777) == (0640 & ~umask(022)),
          "openat_dprotected_np(AT_FDCWD, %s, O_CREAT|O_EXCL, mode 0640) -> %d mode %o", path, fd, st.st_mode & 0777);
    if (fd >= 0) { write(fd, "264", 3); close(fd); }
    cur = "guarded_open_np (real path)";
    fd = guarded_open_np(path, &g, GUARD_CLOSE | GUARD_DUP, O_RDONLY);
    CHECK(fd >= 0, "guarded_open_np(%s) -> %d errno %d", path, fd, fd < 0 ? errno : 0);
    if (fd >= 0) guarded_close_np(fd, &g);
    unlink(path);

    // Foundation: what an app's save goes through
    @autoreleasepool {
        NSString *dir = NSTemporaryDirectory();
        NSData *d = [@"x86sim#264" dataUsingEncoding:NSUTF8StringEncoding];
        NSDataWritingOptions opts[] = {NSDataWritingAtomic, NSDataWritingFileProtectionComplete,
                                       NSDataWritingFileProtectionCompleteUnlessOpen,
                                       NSDataWritingFileProtectionCompleteUntilFirstUserAuthentication,
                                       NSDataWritingFileProtectionNone};
        for (int k = 0; k < 5; k++) {
            for (int atomic = 0; atomic < 2; atomic++) {
                NSString *f = [dir stringByAppendingPathComponent:[NSString stringWithFormat:@"dprotfault-%d-%d", k, atomic]];
                NSError *err = nil;
                cur = "-[NSData writeToFile:options:error:]";
                BOOL ok = [d writeToFile:f options:opts[k] | (atomic ? NSDataWritingAtomic : 0) error:&err];
                NSData *back = [NSData dataWithContentsOfFile:f];
                CHECK(ok && [back isEqual:d], "NSData writeToFile options %#lx -> %d %s", (unsigned long)(opts[k] | (atomic ? NSDataWritingAtomic : 0)),
                      ok, err ? err.description.UTF8String : "");
                [[NSFileManager defaultManager] removeItemAtPath:f error:nil];
            }
        }
        NSString *f = [dir stringByAppendingPathComponent:@"dprotfault-fm"];
        cur = "-[NSFileManager createFileAtPath:contents:attributes:]";
        BOOL ok = [[NSFileManager defaultManager] createFileAtPath:f contents:d
                                                        attributes:@{NSFileProtectionKey: NSFileProtectionComplete}];
        CHECK(ok && [[NSData dataWithContentsOfFile:f] isEqual:d], "NSFileManager createFileAtPath (NSFileProtectionComplete) -> %d", ok);
        [[NSFileManager defaultManager] removeItemAtPath:f error:nil];
    }
    printf("dprotfault: %d BAD\n", bad);
    return bad;
}
