// Force each possible short-write boundary in the production sender.
#include <assert.h>
#include <errno.h>
#include <string.h>
#include <unistd.h>
#include <sys/socket.h>
#include <sys/uio.h>

static ssize_t capture(int, const struct msghdr*, int);
#define sendmsg capture
#include "../../host/metalhostd/vkmtl_send.h"
#undef sendmsg

static unsigned char received[64];
static size_t used, limit;
static int calls, passed_fd, real_socket;
static ssize_t capture(int sock, const struct msghdr* m, int flags) {
	if (real_socket) return sendmsg(sock, m, flags);
	assert(sock == 3 && flags == 0);
	if (!used && passed_fd >= 0) {
		const struct cmsghdr* c = CMSG_FIRSTHDR(m);
		int fd;
		assert(c && c->cmsg_level == SOL_SOCKET && c->cmsg_type == SCM_RIGHTS);
		assert(c->cmsg_len == CMSG_LEN(sizeof(fd)));
		memcpy(&fd, CMSG_DATA(c), sizeof(fd));
		assert(fd == passed_fd);
	} else {
		assert(!m->msg_control && !m->msg_controllen);
	}
	if (++calls == 1) { errno = EINTR; return -1; }
	size_t n = 0;
	for (size_t i = 0; i < (size_t)m->msg_iovlen && n < limit; i++) {
		size_t take = m->msg_iov[i].iov_len;
		if (take > limit - n) take = limit - n;
		assert(used + take <= sizeof(received));
		memcpy(received + used, m->msg_iov[i].iov_base, take);
		n += take; used += take;
	}
	return (ssize_t)n;
}

int main(void) {
	const unsigned char expected[] = {
		8,0,0,0, 27,0,0,0, 0,0,0,0,0,0,0,0,
		1,0,0,0,0,0,0,0, 2,0,0,0,0,0,0,0, 1,0,0,0, 0,0,0,0, 'a','b','c'
	};
	for (passed_fd = -1; passed_fd <= 0; passed_fd++) {
		for (limit = 1; limit <= sizeof(expected); limit++) {
			used = calls = 0;
			assert(!vk_write_frame(3, VKMTL_CB_COMMIT, 0, expected + 16, 24, "abc", 3, passed_fd));
			assert(used == sizeof(expected) && !memcmp(received, expected, used));
			if (limit == used) assert(calls == 2); // EINTR then one successful call
		}
	}
	passed_fd = -1;
	used = calls = 0;
	assert(!vk_write_frame(3, VKMTL_HELLO, 42, NULL, 0, NULL, 0, -1));
	assert(used == 16 && received[0] == VKMTL_HELLO && received[4] == 0 && received[8] == 42);
	used = calls = 0;
	limit = 0;
	assert(vk_write_frame(3, 8, 0, NULL, 0, NULL, 0, -1) < 0 && errno == EPIPE);
	assert(vk_write_frame(3, 8, 0, "x", 1, NULL, UINT32_MAX, -1) < 0 && errno == EMSGSIZE);
	assert(calls == 2 && used == 0);
	// Match mtlvk's 16-byte recvmsg followed by a payload read.
	int pair[2], pipefd[2], fd;
	assert(!socketpair(AF_UNIX, SOCK_STREAM, 0, pair) && !pipe(pipefd));
	real_socket = 1;
	assert(!vk_write_frame(pair[0], VKMTL_BUF_NEW, 42, "data", 4, NULL, 0, pipefd[1]));
	close(pipefd[1]);
	vkmtl_hdr header;
	struct iovec iov = { &header, sizeof(header) };
	union { struct cmsghdr c; char buf[CMSG_SPACE(sizeof(int))]; } control;
	struct msghdr msg = { 0 };
	msg.msg_iov = &iov; msg.msg_iovlen = 1;
	msg.msg_control = control.buf; msg.msg_controllen = sizeof(control.buf);
	assert(recvmsg(pair[1], &msg, MSG_WAITALL) == (ssize_t)sizeof(header));
	assert(header.op == VKMTL_BUF_NEW && header.seq == 42 && header.size == 4);
	struct cmsghdr* c = CMSG_FIRSTHDR(&msg);
	assert(c && c->cmsg_level == SOL_SOCKET && c->cmsg_type == SCM_RIGHTS);
	assert(c->cmsg_len == CMSG_LEN(sizeof(fd)) && !(msg.msg_flags & MSG_CTRUNC));
	memcpy(&fd, CMSG_DATA(c), sizeof(fd));
	assert(recv(pair[1], received, 4, MSG_WAITALL) == 4 && !memcmp(received, "data", 4));
	assert(write(fd, "x", 1) == 1 && read(pipefd[0], received, 1) == 1 && received[0] == 'x');
	close(fd); close(pipefd[0]); close(pair[0]); close(pair[1]);
	return 0;
}
