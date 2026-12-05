// Exercise host/iosurfaced/broker_plane.h over a real AF_UNIX socketpair with SCM_RIGHTS.
// Build: clang -std=c11 -Wall -Wextra -Werror -O1 -g -fsanitize=address,undefined \
//          -I host/metalhostd tests/iosurfaced/broker_plane.c -lpthread -o broker_plane_test
#define _DARWIN_C_SOURCE
#define _GNU_SOURCE
#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <unistd.h>

typedef struct {
	uint32_t width, height, bytesPerRow, offset, pixelFormat, planeCount;
	uint32_t bytesPerElement, elementWidth, elementHeight, allocSize;
} SurfaceState;

typedef struct xpc_shmem_obj {
	int fd;
	size_t len;
	void* map;
	void* alias;
} xpc_shmem_obj;

typedef xpc_shmem_obj* xpc_object_t;

typedef struct {
	void* mem;
	size_t mapsize;
	uint64_t gpuObject;
	xpc_object_t memory;
	SurfaceState st;
} Surf;

static size_t gPageSize = 16384;
static xpc_shmem_obj* gActiveShmem;
static int gLiveShmems;
static int gShmemCreates;
static bool gBreakSameBacking;
static dev_t gLastShmemDev;
static ino_t gLastShmemIno;

static int makeUnlinkedFile(size_t len) {
	const char* dir = getenv("TMPDIR");
	if (!dir || !*dir) dir = "/var/tmp";
	char path[512];
	int n = snprintf(path, sizeof(path), "%s/x86sim-broker-test-XXXXXX", dir);
	assert(n > 0 && (size_t)n < sizeof(path));
	int fd = mkstemp(path);
	assert(fd >= 0);
	assert(unlink(path) == 0);
	assert(ftruncate(fd, (off_t)len) == 0);
	return fd;
}

static xpc_object_t xpc_shmem_create(void* addr, size_t len) {
	gShmemCreates++;
	xpc_shmem_obj* obj = calloc(1, sizeof(*obj));
	assert(obj != NULL);
	obj->fd = makeUnlinkedFile(len);
	obj->len = len;
	obj->map = addr;
	struct stat st;
	assert(fstat(obj->fd, &st) == 0);
	gLastShmemDev = st.st_dev;
	gLastShmemIno = st.st_ino;
	gActiveShmem = obj;
	gLiveShmems++;
	return obj;
}

static size_t xpc_shmem_map(xpc_object_t memory, void** out) {
	void* p = mmap(NULL, memory->len, PROT_READ | PROT_WRITE, MAP_SHARED, memory->fd, 0);
	if (p == MAP_FAILED) return 0;
	memory->alias = p;
	*out = p;
	return memory->len;
}

static void xpc_release(xpc_object_t memory) {
	if (!memory) return;
	if (gActiveShmem == memory) gActiveShmem = NULL;
	if (memory->fd >= 0) close(memory->fd);
	free(memory);
	gLiveShmems--;
}

static int broker_syscall(int num, ...) {
	assert(num == 599);
	va_list ap;
	va_start(ap, num);
	uint64_t addr = va_arg(ap, uint64_t);
	uint64_t size = va_arg(ap, uint64_t);
	uint64_t* off = va_arg(ap, uint64_t*);
	uint32_t* shared = va_arg(ap, uint32_t*);
	va_end(ap);
	if (!gActiveShmem || size != gActiveShmem->len) return -1;
	*off = 0;
	*shared = 1;
	if (addr == (uint64_t)(uintptr_t)gActiveShmem->map) return dup(gActiveShmem->fd);
	if (addr == (uint64_t)(uintptr_t)gActiveShmem->alias) {
		if (gBreakSameBacking) return makeUnlinkedFile((size_t)size);
		return dup(gActiveShmem->fd);
	}
	return -1;
}

#define BROKER_PLANE_TEST 1
#define broker_getpagesize() (gPageSize)
#include "../../host/iosurfaced/broker_plane.h"

typedef struct {
	int fd;
	bool rejectBind;
	uint32_t objDelCount;
	uint32_t bindCount;
	uint32_t layoutCount;
} MockServer;

static bool readExact(int fd, void* dst, size_t n) {
	char* p = dst;
	while (n) {
		ssize_t r = read(fd, p, n);
		if (r < 0 && errno == EINTR) continue;
		if (r <= 0) return false;
		p += r;
		n -= (size_t)r;
	}
	return true;
}

static bool writeExact(int fd, const void* src, size_t n) {
	const char* p = src;
	while (n) {
		ssize_t w = write(fd, p, n);
		if (w < 0 && errno == EINTR) continue;
		if (w <= 0) return false;
		p += w;
		n -= (size_t)w;
	}
	return true;
}

static bool recvHdrFd(int fd, vkmtl_hdr* h, int* outFd) {
	*outFd = -1;
	char* p = (char*)h;
	size_t got = 0;
	while (got < sizeof(*h)) {
		struct iovec iov = {p + got, sizeof(*h) - got};
		union { struct cmsghdr align; char bytes[CMSG_SPACE(sizeof(int) * 2)]; } ctrl;
		struct msghdr msg = {0};
		msg.msg_iov = &iov;
		msg.msg_iovlen = 1;
		msg.msg_control = ctrl.bytes;
		msg.msg_controllen = sizeof(ctrl.bytes);
		ssize_t n;
		do { n = recvmsg(fd, &msg, 0); } while (n < 0 && errno == EINTR);
		if (n <= 0) return false;
		for (struct cmsghdr* c = CMSG_FIRSTHDR(&msg); c; c = CMSG_NXTHDR(&msg, c)) {
			if (c->cmsg_level == SOL_SOCKET && c->cmsg_type == SCM_RIGHTS) {
				int received = -1;
				memcpy(&received, CMSG_DATA(c), sizeof(received));
				if (*outFd < 0) *outFd = received;
				else close(received);
			}
		}
		got += (size_t)n;
	}
	return true;
}

static uint32_t llvmpipePitch(uint32_t w) {
	// Align width in pixels to 16-pixel (64-byte) tiles, matching llvmpipe linear BGRA8/RGBA8.
	return ((w + 15u) & ~15u) * 4u;
}

static void* mockServerThread(void* arg) {
	MockServer* srv = arg;
	vkmtl_hdr h;
	int fd = -1;
	while (recvHdrFd(srv->fd, &h, &fd)) {
		unsigned char body[128];
		assert(h.size <= sizeof(body));
		if (h.size) assert(readExact(srv->fd, body, h.size));
		if (h.op == VKMTL_HELLO) {
			assert(fd < 0);
			const char name[] = "llvmpipe-test";
			uint32_t nameLen = (uint32_t)(sizeof(name) - 1);
			unsigned char rep[64];
			memset(rep, 0, sizeof(rep));
			memcpy(rep + 28, &nameLen, 4);
			memcpy(rep + 32, name, nameLen);
			uint32_t caps = VKMTL_CAP_ALLOC_SURFACE | VKMTL_CAP_BROKER_SURFACE |
			                VKMTL_CAP_SURFACE_PITCH | VKMTL_CAP_BROKER_SURFACE_FD;
			memcpy(rep + 32 + nameLen, &caps, 4);
			vkmtl_hdr rh = {VKMTL_HELLO | VKMTL_REPLY, 36 + nameLen, h.seq};
			assert(writeExact(srv->fd, &rh, sizeof(rh)));
			assert(writeExact(srv->fd, rep, rh.size));
		} else if (h.op == VKMTL_TEX_SURFACE_LAYOUT) {
			assert(fd < 0 && h.size == sizeof(broker_layout_req));
			srv->layoutCount++;
			broker_layout_req req;
			memcpy(&req, body, sizeof(req));
			uint32_t dp = llvmpipePitch(req.w);
			broker_layout_rep rep = {-1, 0, 0, 0};
			if (req.pitch == 0 || req.pitch == dp) {
				uint64_t rows = (uint64_t)dp * req.h;
				uint64_t logical = req.logical ? req.logical : rows;
				uint64_t extraRows = (4u - req.h % 4u) % 4u;
				uint64_t required = rows + extraRows * dp;
				if (logical >= rows && logical - rows < 65536) {
					uint64_t base = required > logical ? required : logical;
					rep.status = 0;
					rep.pitch = dp;
					rep.logical = logical;
					rep.mapped = (base + 4095u) & ~4095ull;
				}
			}
			vkmtl_hdr rh = {VKMTL_TEX_SURFACE_LAYOUT | VKMTL_REPLY, sizeof(rep), h.seq};
			assert(writeExact(srv->fd, &rh, sizeof(rh)));
			assert(writeExact(srv->fd, &rep, sizeof(rep)));
		} else if (h.op == VKMTL_TEX_BIND_SURFACE) {
			assert(fd >= 0 && h.size == sizeof(broker_surface_req));
			srv->bindCount++;
			broker_surface_req req;
			memcpy(&req, body, sizeof(req));
			struct stat st;
			assert(fstat(fd, &st) == 0);
			assert(st.st_dev == gLastShmemDev && st.st_ino == gLastShmemIno);
			assert((uint64_t)st.st_size == req.mapped);
			assert(req.mapped % gPageSize == 0);
			close(fd);
			fd = -1;
			uint32_t rep[4] = {0, 0, 0, 0};
			if (srv->rejectBind) {
				int32_t err = -1;
				memcpy(rep, &err, sizeof(err));
			} else {
				rep[1] = (uint32_t)req.pitch;
				uint64_t rid = 0x1000u + req.id;
				memcpy(rep + 2, &rid, sizeof(rid));
			}
			vkmtl_hdr rh = {VKMTL_TEX_BIND_SURFACE | VKMTL_REPLY, sizeof(rep), h.seq};
			assert(writeExact(srv->fd, &rh, sizeof(rh)));
			assert(writeExact(srv->fd, rep, sizeof(rep)));
		} else if (h.op == VKMTL_OBJ_DEL) {
			assert(fd < 0 && h.size == sizeof(uint64_t));
			srv->objDelCount++;
		} else {
			assert(!"unexpected op");
		}
		if (fd >= 0) { close(fd); fd = -1; }
	}
	return NULL;
}

static Surf makeSurf(uint32_t w, uint32_t h, uint32_t bpr) {
	Surf s;
	memset(&s, 0, sizeof(s));
	s.st.width = w;
	s.st.height = h;
	s.st.bytesPerRow = bpr;
	s.st.pixelFormat = 0x42475241u; // 'BGRA'
	s.st.bytesPerElement = 4;
	s.st.elementWidth = 1;
	s.st.elementHeight = 1;
	uint64_t alloc = (uint64_t)bpr * h;
	s.st.allocSize = (uint32_t)alloc;
	s.mapsize = (size_t)((alloc + gPageSize - 1) & ~(gPageSize - 1));
	return s;
}

int main(void) {
	int sv[2];
	assert(socketpair(AF_UNIX, SOCK_STREAM, 0, sv) == 0);
	MockServer srv = {.fd = sv[1]};
	pthread_t thr;
	assert(pthread_create(&thr, NULL, mockServerThread, &srv) == 0);

	gpuSocket = sv[0];
	assert(handshakeGPU());
	assert(driverPitch && brokerSurfaceFd);

	// 1. 16 KiB arm64 guest page rounding for Compose sizes (including 804x1748!).
	const struct { uint32_t w, h, expectedPitch; uint64_t expectedLogical, expectedMapped; } cases[] = {
		{804, 1748, 3264, 5705472, 5718016},
		{804, 968, 3264, 3159552, 3162112},
		{1206, 2622, 4864, 12753408, 12763136},
	};
	for (size_t i = 0; i < sizeof(cases) / sizeof(cases[0]); i++) {
		uint32_t initBpr = ((cases[i].w * 4u) + 255u) & ~255u;
		Surf s = makeSurf(cases[i].w, cases[i].h, initBpr);
		assert(allocateGPUPlane(&s, s.st.allocSize, true, false));
		assert(s.st.bytesPerRow == cases[i].expectedPitch);
		assert(s.st.allocSize == cases[i].expectedLogical);
		assert(s.mapsize == cases[i].expectedMapped);
		assert(s.mapsize % 16384 == 0);
		assert(s.gpuObject != 0 && s.mem != NULL && s.memory != NULL);
		releaseGPU(s.gpuObject);
		xpc_release(s.memory);
		munmap(s.mem, s.mapsize);
		assert(gLiveShmems == 0);
	}

	// 2. Non-direct explicit pitch fails in TEX_SURFACE_LAYOUT without allocating shmem.
	int createsBefore = gShmemCreates;
	Surf nonDirect = makeSurf(804, 968, 3328);
	assert(!allocateGPUPlane(&nonDirect, nonDirect.st.allocSize, false, true));
	assert(gShmemCreates == createsBefore && gLiveShmems == 0 && nonDirect.gpuObject == 0);

	// 3. Snapshot inode mismatch in sameBacking aborts before TEX_BIND_SURFACE and leaks nothing.
	uint32_t bindsBefore = srv.bindCount;
	gBreakSameBacking = true;
	Surf snap = makeSurf(804, 968, 3328);
	assert(!allocateGPUPlane(&snap, snap.st.allocSize, true, false));
	assert(srv.bindCount == bindsBefore && gLiveShmems == 0 && snap.memory == NULL && snap.mem == NULL);
	gBreakSameBacking = false;

	// 4. Server rejecting TEX_BIND_SURFACE cleans up mapping and xpc_object_t without leaking.
	srv.rejectBind = true;
	Surf rejected = makeSurf(804, 968, 3328);
	assert(!allocateGPUPlane(&rejected, rejected.st.allocSize, true, false));
	assert(gLiveShmems == 0 && rejected.gpuObject == 0 && rejected.memory == NULL && rejected.mem == NULL);
	srv.rejectBind = false;

	disconnectGPU();
	assert(pthread_join(thr, NULL) == 0);
	close(sv[1]);
	assert(srv.objDelCount == 3 && srv.bindCount == 4 && srv.layoutCount == 6);
	return 0;
}
