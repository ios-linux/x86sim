// A user's inserted library (x86sim launch --env DYLD_INSERT_LIBRARIES=...): its constructor appends
// "insmark loaded pid <pid> insert <DYLD_INSERT_LIBRARIES>" to $INSMARK_OUT (a device path) and to standard error.
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

__attribute__((constructor)) static void insmark(void) {
	const char *ins = getenv("DYLD_INSERT_LIBRARIES"), *out = getenv("INSMARK_OUT");
	char line[4096];
	int n = snprintf(line, sizeof line, "insmark loaded pid %d insert %s\n", getpid(), ins ? ins : "(none)");
	if (n > (int)sizeof line - 1) n = sizeof line - 1;
	write(2, line, n);
	if (out) {
		int fd = open(out, O_WRONLY | O_CREAT | O_APPEND, 0644);
		if (fd >= 0) {
			write(fd, line, n);
			close(fd);
		}
	}
}
